mod actions;
mod app;
mod bindings;
mod exchanges;
mod models;
mod renderer;
#[cfg(test)]
mod test_support;
mod trader;
mod utils;

use crate::actions::exit_position;
use crate::app::{App, Input, Modifiers, Screen};
use crate::bindings::quit_requested;
use crate::exchanges::ExchangeFactory;
use crate::models::{Orders, Timestamp};
use crate::renderer::Renderer;
use crate::trader::Trader;
use crate::utils::{allow_sleep, prevent_sleep};
use anyhow::Context;
use console::Term;
use font_kit::family_name::FamilyName;
use font_kit::font::Font;
use font_kit::properties::Properties;
use font_kit::source::SystemSource;
use minifb::{MouseMode, Window, WindowOptions};
use models::{Config, Interval, LogManager};
use std::sync::mpsc;

fn main() {
    let (logs_sender, logs_receiver) = mpsc::channel();
    let (orders_sender, orders_receiver) = mpsc::channel();

    let mut logs_manager = LogManager::new(logs_receiver, Term::stdout(), false);

    let config = Config::load().unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error loading config: {err:#}"));
        std::process::exit(1);
    });

    if let Err(err) = config.validate() {
        logs_manager.log_error(&format!("Invalid config: {err}"));
        std::process::exit(1);
    }

    logs_manager.set_with_sound(config.sound);

    let interval = Interval::M1;
    let mut exchange = ExchangeFactory::create(
        config.exchange,
        config.symbol.clone(),
        200,
        &config,
        logs_sender.clone(),
        orders_sender,
    );

    let (symbol, shared_state) = exchange.start(interval).unwrap_or_else(|err| {
        logs_manager.log_error(&format!("Error starting streams: {err:#}"));
        std::process::exit(1);
    });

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
        logs_manager.log_error(&format!("Error creating window: {err}"));
        std::process::exit(1);
    });
    window.set_target_fps(120);

    let trader = Trader::new(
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
        logs_manager.log_error(&format!("Error loading font: {err:#}"));
        std::process::exit(1);
    });
    let mut renderer = Renderer::new(
        config.window_width,
        config.window_height,
        symbol.tick_size,
        config.theme,
        font,
    );

    // Cmd + Q goes to the app menu, not to `quit_requested`.
    #[cfg(target_os = "macos")]
    unsafe {
        utils::quit_closes_window(window.get_window_handle());
    }

    prevent_sleep();

    let mut app = App::new(trader, interval, shared_state.clone(), logs_sender);
    let mut input = Input::default();
    let mut force_redraw = true;
    while window.is_open() && !quit_requested(|key| window.is_key_down(key)) {
        force_redraw = force_redraw || app.consume_orders(&orders_receiver);
        force_redraw |= app.scan_alerts();
        app.sync_market();

        logs_manager.consume();

        let mods = Modifiers::read(&window);
        let commands = input.read(&window, mods, |x, y| renderer.click_target(x, y));
        let mut screen = Screen {
            renderer: &mut renderer,
            logs: &mut logs_manager,
        };
        force_redraw |= app.apply(&commands, exchange.as_ref(), &mut screen);
        force_redraw |= app.check_stop_loss(exchange.as_ref());

        let (window_width, window_height) = window.get_size();
        renderer.set_size(window_width, window_height);
        renderer.render(
            &shared_state,
            &app.trader,
            logs_manager.status(),
            app.interval,
            &app.alerts,
            &app.volume_alerts,
            mods.ctrl,
            force_redraw,
        );

        let mouse = window
            .get_mouse_pos(MouseMode::Discard)
            .map(|(x, y)| (x as i32, y as i32));
        let pixels_buffer = renderer.compose(
            &app.trader,
            mouse,
            mods.ctrl,
            mods.shift,
            logs_manager.recent_log(Timestamp::now()),
        );
        if let Err(err) = window.update_with_buffer(pixels_buffer, window_width, window_height) {
            logs_manager.log_error(&format!("Error updating window: {err}"));
            break;
        }

        force_redraw = false;
    }

    if config.cleanup_on_shutdown {
        app.consume_orders(&orders_receiver);
        exit_position(&app.trader, exchange.as_ref());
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
