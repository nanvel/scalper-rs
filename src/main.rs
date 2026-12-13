mod actions;
mod exchanges;
mod models;
mod renderer;
mod trader;
mod utils;

use crate::actions::{drain_orders, exit_position};
use crate::exchanges::ExchangeFactory;
use crate::models::{Log, LogLevel, Orders, Sound, Timestamp};
use crate::renderer::Renderer;
use crate::trader::Trader;
use crate::utils::{allow_sleep, prevent_sleep};
use anyhow::Context;
use console::Term;
use font_kit::family_name::FamilyName;
use font_kit::font::Font;
use font_kit::properties::Properties;
use font_kit::source::SystemSource;
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use models::{AlertTriggerType, Alerts, Config, Interval, LogManager};
use rust_decimal::Decimal;
use std::sync::mpsc;

fn main() {
    let (logs_sender, logs_receiver) = mpsc::channel();
    let (orders_sender, orders_receiver) = mpsc::channel();

    let mut logs_manager = LogManager::new(logs_receiver, Term::stdout(), false);

    let config = Config::load().unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error loading config: {:#}", err));
        std::process::exit(1);
    });

    if let Err(err) = config.validate() {
        logs_manager.log_error(&format!("Invalid config: {}", err));
        std::process::exit(1);
    }

    logs_manager.set_with_sound(config.sound);

    let mut interval = Interval::M1;
    let mut exchange = ExchangeFactory::create(
        config.exchange.as_str(),
        config.symbol.clone(),
        200,
        &config,
        logs_sender.clone(),
        orders_sender,
    )
    .unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error creating exchange: {}", err));
        std::process::exit(1);
    });

    let (symbol, shared_state) = exchange.start(interval).unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error starting streams: {:#}", err));
        std::process::exit(1);
    });

    let mut alerts = Alerts::new();

    let mut window = Window::new(
        &format!("{} - {}", symbol.slug, exchange.name()),
        config.window_width,
        config.window_height,
        WindowOptions {
            resize: true,
            ..WindowOptions::default()
        },
    )
    .unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error creating window: {}", err));
        std::process::exit(1);
    });
    window.set_target_fps(120);

    let mut trader = Trader::new(
        symbol.clone(),
        Orders::new(),
        [
            config.lot_mult_1,
            config.lot_mult_2,
            config.lot_mult_3,
            config.lot_mult_4,
        ],
        config.lot_size,
        config.sl_pnl,
    );

    let font = load_font().unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error loading font: {:#}", err));
        std::process::exit(1);
    });
    let mut renderer = Renderer::new(
        config.window_width,
        config.window_height,
        symbol.tick_size,
        config.theme,
        font,
    );

    prevent_sleep();

    let consume_orders = |trader: &mut Trader| {
        let drained = drain_orders(&orders_receiver, trader);
        for order in drained.filled {
            logs_sender
                .send(Log::new(
                    LogLevel::Info,
                    order.to_string(),
                    Some(Sound::OrderFilled),
                ))
                .ok();
        }
        drained.any
    };

    let mut force_redraw = true;
    let mut left_was_pressed = false;
    let mut sl_triggered = false;
    while window.is_open() && !window.is_key_down(Key::Escape) {
        force_redraw = force_redraw || consume_orders(&mut trader);

        if let (Some(bid), Some(ask)) = (trader.bid, trader.ask) {
            for alert in alerts.scan(bid, ask) {
                logs_sender
                    .send(Log::new(
                        LogLevel::Info,
                        format!("Price alert triggered at {:.8}", alert.price),
                        Some(Sound::Alert),
                    ))
                    .unwrap();
                force_redraw = true;
            }
        }

        {
            let order_book = shared_state.order_book.read().unwrap();
            trader.set_market(order_book.bid(), order_book.ask(), order_book.online);
        }

        logs_manager.consume();

        let ctrl_pressed = window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl);
        let shift_pressed =
            window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift);

        if window.is_key_pressed(Key::Key1, minifb::KeyRepeat::No) {
            trader.set_size_multiplier_index(0);
        }

        if window.is_key_pressed(Key::Key2, minifb::KeyRepeat::No) {
            trader.set_size_multiplier_index(1);
        }

        if window.is_key_pressed(Key::Key3, minifb::KeyRepeat::No) {
            trader.set_size_multiplier_index(2);
        }

        if window.is_key_pressed(Key::Key4, minifb::KeyRepeat::No) {
            trader.set_size_multiplier_index(3);
        }

        let opening_key_pressed = window.is_key_pressed(Key::Equal, minifb::KeyRepeat::No)
            || window.is_key_pressed(Key::Minus, minifb::KeyRepeat::No)
            || window.is_key_pressed(Key::R, minifb::KeyRepeat::No)
            || (ctrl_pressed && window.get_mouse_down(MouseButton::Left) && !left_was_pressed);
        if opening_key_pressed && !trader.is_online() {
            logs_sender
                .send(Log::new(
                    LogLevel::Warning,
                    "Market data offline, order not sent".to_string(),
                    None,
                ))
                .ok();
        }

        if window.is_key_pressed(Key::Equal, minifb::KeyRepeat::No)
            && let Some(new_order) = trader.market_buy()
        {
            exchange.place_order(new_order);
        }

        if window.is_key_pressed(Key::Minus, minifb::KeyRepeat::No)
            && let Some(new_order) = trader.market_sell()
        {
            exchange.place_order(new_order);
        }

        if window.is_key_pressed(Key::Key0, minifb::KeyRepeat::No)
            && let Some(new_order) = trader.flat()
        {
            exchange.place_order(new_order);
        }

        if window.is_key_pressed(Key::R, minifb::KeyRepeat::No)
            && let Some(new_order) = trader.reverse()
        {
            exchange.place_order(new_order);
        }

        if window.is_key_pressed(Key::N, minifb::KeyRepeat::No) {
            shared_state.order_flow.write().unwrap().reset();
            renderer.reset_volume_range();
        }

        if window.is_key_pressed(Key::Up, minifb::KeyRepeat::No) && shift_pressed {
            renderer.scale_out();
            force_redraw = true;
        }

        if window.is_key_pressed(Key::Down, minifb::KeyRepeat::No) && shift_pressed {
            renderer.scale_in();
            force_redraw = true;
        }

        if window.is_key_pressed(Key::Right, minifb::KeyRepeat::No) && shift_pressed {
            let new_interval = interval.up();
            if new_interval != interval {
                interval = new_interval;
                exchange.set_interval(new_interval);
                force_redraw = true;
            }
        }

        if window.is_key_pressed(Key::Left, minifb::KeyRepeat::No) && shift_pressed {
            let new_interval = interval.down();
            if new_interval != interval {
                interval = new_interval;
                exchange.set_interval(new_interval);
                force_redraw = true;
            }
        }

        let left_pressed = window.get_mouse_down(MouseButton::Left);
        if left_pressed
            && !left_was_pressed
            && let Some((_x, y)) = window.get_mouse_pos(MouseMode::Clamp)
        {
            let price = renderer.px_to_price(y as i32);
            if ctrl_pressed {
                if price > Decimal::ZERO {
                    if shift_pressed {
                        if let Some(new_order) = trader.stop(price) {
                            exchange.place_order(new_order);
                        }
                    } else {
                        if let Some(new_order) = trader.limit(price) {
                            exchange.place_order(new_order);
                        }
                    };
                    force_redraw = true;
                }
            } else if shift_pressed && trader.bid.is_some() {
                alerts.add_alert(
                    price,
                    if trader.bid.unwrap() >= price {
                        AlertTriggerType::Lte
                    } else {
                        AlertTriggerType::Gte
                    },
                );
                force_redraw = true;
            }
        }
        left_was_pressed = left_pressed;

        if window.is_key_pressed(Key::H, minifb::KeyRepeat::No) {
            renderer.toggle_help();
        }

        if window.is_key_pressed(Key::Backspace, minifb::KeyRepeat::No) {
            logs_manager.dismiss();
        }

        if window.is_key_pressed(Key::C, minifb::KeyRepeat::No) {
            for o in trader.get_open_orders() {
                exchange.cancel_order(o.clone());
            }
            alerts.clear();
            force_redraw = true;
        }

        if !sl_triggered && trader.sl_breached() {
            sl_triggered = true;
            exit_position(&trader, exchange.as_ref());
            force_redraw = true;

            logs_sender
                .send(Log::new(
                    LogLevel::Error("SL HIT".to_string()),
                    format!("Stop-loss triggered at pnl: {:.2}", trader.get_pnl()),
                    None,
                ))
                .ok();
        }

        let (window_width, window_height) = window.get_size();
        renderer.set_size(window_width, window_height);
        renderer.render(
            &shared_state,
            &trader,
            logs_manager.status(),
            interval,
            &alerts,
            ctrl_pressed,
            force_redraw,
        );

        let mouse_y = window
            .get_mouse_pos(MouseMode::Discard)
            .map(|(_x, y)| y as i32);
        let pixels_buffer = renderer.compose(
            &trader,
            mouse_y,
            ctrl_pressed,
            shift_pressed,
            logs_manager.recent_log(Timestamp::now()),
        );
        window
            .update_with_buffer(pixels_buffer, window_width, window_height)
            .unwrap();

        force_redraw = false;
    }

    if config.cleanup_on_shutdown {
        consume_orders(&mut trader);
        exit_position(&trader, exchange.as_ref());
    }

    exchange.stop();

    logs_manager.consume();

    allow_sleep();
}

/// Loads the system monospace font used for all UI text.
fn load_font() -> anyhow::Result<Font> {
    let handle = SystemSource::new()
        .select_best_match(&[FamilyName::Monospace], &Properties::new())
        .context("No monospace font found")?;
    handle.load().context("Failed to load monospace font")
}
