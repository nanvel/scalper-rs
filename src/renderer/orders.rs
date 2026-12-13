use super::Renderer;
use super::text::{LABEL_FONT, LABEL_HEIGHT, format_price, signed, stack_labels};
use crate::models::{Alerts, Color, Order, OrderSide, OrderType};
use crate::trader::Trader;
use f64_fixed::to_fixed_string;
use raqote::{DrawOptions, DrawTarget, LineCap, LineJoin, PathBuilder, Point, Source, StrokeStyle};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

/// Short tag for an open order line, e.g. `LMT BUY 0.012` or `STP SELL 0.012`.
/// Shows the quantity still to fill.
pub(crate) fn order_tag(order: &Order) -> String {
    let kind = match order.order_type {
        OrderType::Limit => "LMT",
        OrderType::Stop => "STP",
        OrderType::Market => "MKT",
    };
    let side = match order.order_side {
        OrderSide::Buy => "BUY",
        OrderSide::Sell => "SELL",
    };
    let remaining = (order.quantity - order.executed_quantity).max(Decimal::ZERO);
    format!("{} {} {}", kind, side, remaining.normalize())
}

impl Renderer {
    pub(super) fn draw_orders(
        &mut self,
        trader: &Trader,
        price: Decimal,
        scale_step: Decimal,
        alerts: &Alerts,
    ) {
        let area = self.layout.orders_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        // scale
        let tick_price = (self.center_price / scale_step).floor() * scale_step;
        self.draw_axis_price(tick_price);
        for i in 1..5 {
            self.draw_axis_price(tick_price + scale_step * Decimal::from(i));
        }
        for i in 1..5 {
            self.draw_axis_price(tick_price - scale_step * Decimal::from(i));
        }

        // current price line
        self.stroke_axis_line(price, self.color_schema.crosshair, 1.0);

        // orders: limits solid, stops dashed
        for order in trader.get_open_orders() {
            let color = self.side_color(&order.order_side);
            let dash_array = if order.order_type == OrderType::Stop {
                vec![3.0, 3.0]
            } else {
                Vec::new()
            };
            self.stroke_order_line(order.price, color, LineCap::Butt, dash_array);
        }

        for price_alert in alerts.alerts.iter() {
            self.stroke_order_line(
                price_alert.price,
                self.color_schema.alert,
                LineCap::Round,
                Vec::new(),
            );
        }

        // Last fill: a small triangle at the left of the price axis, pointing at the price.
        // The position's average entry is the full-width line drawn in `compose`.
        if let Some(order) = trader.get_last_closed_order() {
            self.draw_last_fill_marker(order);
        }

        if let Some(alert) = alerts.last_triggered {
            self.stroke_axis_line(alert.price, self.color_schema.alert, 2.0);
        }

        if let Some(sl_price) = trader.get_sl_price() {
            self.stroke_axis_line(sl_price, self.color_schema.sl_line, 2.0);
        }
    }

    fn side_color(&self, side: &OrderSide) -> Color {
        match side {
            OrderSide::Buy => self.color_schema.bid_bar,
            OrderSide::Sell => self.color_schema.ask_bar,
        }
    }

    /// A price label on the price axis.
    fn draw_axis_price(&mut self, price: Decimal) {
        let area = self.layout.orders_area;
        self.dt.draw_text(
            &self.font,
            (14 * 72 / 96) as f32,
            &to_fixed_string(price.to_f64().unwrap_or_default(), 8),
            Point::new(
                (area.left + 4) as f32,
                self.price_to_px(price) as f32 + 4_f32,
            ),
            &Source::Solid(self.color_schema.text_light.into()),
            &DrawOptions::new(),
        );
    }

    /// A line across the whole price axis.
    fn stroke_axis_line(&mut self, price: Decimal, color: Color, width: f32) {
        let area = self.layout.orders_area;
        let y = self.price_to_px(price);
        let mut pb = PathBuilder::new();
        pb.move_to(area.left as f32 + 3_f32, y as f32);
        pb.line_to((area.left + area.width) as f32 - 1_f32, y as f32);
        let path = pb.finish();

        self.dt.stroke(
            &path,
            &Source::Solid(color.into()),
            &StrokeStyle {
                width,
                cap: LineCap::Round,
                join: LineJoin::Round,
                ..Default::default()
            },
            &DrawOptions::new(),
        );
    }

    /// An order or alert line over the right half of the price axis.
    fn stroke_order_line(
        &mut self,
        price: Decimal,
        color: Color,
        cap: LineCap,
        dash_array: Vec<f32>,
    ) {
        let area = self.layout.orders_area;
        let y = self.price_to_px(price);

        let mut pb = PathBuilder::new();
        pb.move_to((area.left + area.width / 2) as f32 - 1_f32, y as f32);
        pb.line_to((area.left + area.width - 1) as f32 + 3_f32, y as f32);
        let path = pb.finish();

        self.dt.stroke(
            &path,
            &Source::Solid(color.into()),
            &StrokeStyle {
                width: 1.0,
                cap,
                join: LineJoin::Round,
                dash_array,
                ..Default::default()
            },
            &DrawOptions::new(),
        );
    }

    fn draw_last_fill_marker(&mut self, order: &Order) {
        let area = self.layout.orders_area;
        let color = self.side_color(&order.order_side);

        let y = self.price_to_px(order.average_price) as f32;
        let x = area.left as f32 + 1_f32;
        let mut pb = PathBuilder::new();
        pb.move_to(x, y - 4_f32);
        pb.line_to(x + 6_f32, y);
        pb.line_to(x, y + 4_f32);
        pb.close();
        self.dt.fill(
            &pb.finish(),
            &Source::Solid(color.into()),
            &DrawOptions::new(),
        );
    }

    /// The average entry line with its unrealised PnL, and a tag for each open order.
    /// Tags sit at the left edge of the chart, spread apart when orders are close
    /// together, with a line across the chart to the order's price on the axis.
    pub(super) fn draw_position(&self, dt: &mut DrawTarget, trader: &Trader) {
        struct Tag {
            y: f32,
            text: String,
            color: Color,
            /// Stops: outlined tag and dashed line, like their line on the axis.
            stop: bool,
            /// Line colour across the chart.
            line: Color,
        }

        let cs = &self.color_schema;
        let area = self.layout.candles_area;
        let axis = self.layout.orders_area;
        let top = area.top as f32;
        let bottom = (area.top + area.height - self.layout.volume_height - 24) as f32;
        let mut tags = Vec::new();

        if let Some(entry) = trader.get_average_entry() {
            let pnl = trader.get_unrealized_pnl();
            let color = match pnl {
                Some(p) if p > Decimal::ZERO => cs.bid_bar,
                Some(p) if p < Decimal::ZERO => cs.ask_bar,
                _ => cs.crosshair,
            };
            let mut text = format!("ENTRY {}", format_price(entry, self.tick_size));
            if let Some(pnl) = pnl {
                text = format!("{}  {}", text, signed(pnl, 2));
                if let Some(ticks) = trader.get_unrealized_ticks() {
                    let with_ticks = format!("{}  {}t", text, signed(ticks, 0));
                    if self.text_width(&with_ticks, LABEL_FONT) <= area.width as f32 / 2_f32 {
                        text = with_ticks;
                    }
                }
            }
            tags.push(Tag {
                y: self.price_to_px(entry) as f32 + 0.5,
                text,
                color,
                stop: false,
                line: color,
            });
        }

        for order in trader.get_open_orders() {
            let color = match order.order_side {
                OrderSide::Buy => cs.bid_bar,
                OrderSide::Sell => cs.ask_bar,
            };
            tags.push(Tag {
                y: self.price_to_px(order.price) as f32 + 0.5,
                text: order_tag(order),
                color,
                stop: order.order_type == OrderType::Stop,
                line: color.with_alpha(110),
            });
        }

        let wanted: Vec<f32> = tags.iter().map(|t| t.y - LABEL_HEIGHT / 2_f32).collect();
        let tops = stack_labels(&wanted, LABEL_HEIGHT, top, bottom);
        let left = area.left as f32 + 4_f32;
        let line_end = (axis.left + axis.width / 2) as f32 - 1_f32;
        for (tag, label_top) in tags.iter().zip(tops) {
            let label_top = label_top.round();
            let width = (self.text_width(&tag.text, LABEL_FONT) + 10_f32).round();
            let right = left + width;
            let mid = label_top + LABEL_HEIGHT / 2_f32;

            // Off-screen prices keep their tag pinned at the edge, without a line.
            if tag.y >= top && tag.y < bottom {
                let mut pb = PathBuilder::new();
                pb.move_to(right, mid);
                if (mid - tag.y).abs() > 1_f32 {
                    // Moved off its line: step back to the price.
                    pb.line_to(right + 8_f32, tag.y);
                }
                pb.line_to(line_end, tag.y);
                dt.stroke(
                    &pb.finish(),
                    &Source::Solid(tag.line.into()),
                    &StrokeStyle {
                        width: 1.0,
                        cap: LineCap::Butt,
                        dash_array: if tag.stop { vec![3.0, 3.0] } else { Vec::new() },
                        ..Default::default()
                    },
                    &DrawOptions::new(),
                );
            }

            if tag.stop {
                self.draw_label(
                    dt,
                    &tag.text,
                    left,
                    label_top,
                    width,
                    cs.background,
                    tag.color,
                );
                let mut pb = PathBuilder::new();
                pb.rect(
                    left + 0.5,
                    label_top + 0.5,
                    width - 1_f32,
                    LABEL_HEIGHT - 1_f32,
                );
                dt.stroke(
                    &pb.finish(),
                    &Source::Solid(tag.color.into()),
                    &StrokeStyle {
                        width: 1.0,
                        ..Default::default()
                    },
                    &DrawOptions::new(),
                );
            } else {
                self.draw_label(
                    dt,
                    &tag.text,
                    left,
                    label_top,
                    width,
                    tag.color,
                    cs.background,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::prelude::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn order_tag_shows_type_side_and_remaining_quantity() {
        use crate::models::OrderStatus;
        use crate::models::orders::tests::order;
        let mut o = order("1", OrderSide::Buy, OrderStatus::Pending, "0", false);
        o.quantity = dec("0.0120");
        assert_eq!(order_tag(&o), "LMT BUY 0.012");
        o.order_type = OrderType::Stop;
        o.order_side = OrderSide::Sell;
        o.executed_quantity = dec("0.002");
        assert_eq!(order_tag(&o), "STP SELL 0.01");
    }
}
