use super::Renderer;
use crate::models::OrderFlowState;
use raqote::{DrawOptions, Source};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromStr, ToPrimitive};

impl Renderer {
    pub(super) fn draw_order_flow(&mut self, order_flow_state: &OrderFlowState) {
        let area = self.layout.order_flow_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            (area.height - self.layout.volume_height) as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        let left = area.left as f32;
        let right = (area.left + area.width) as f32 - 10_f32;
        let max_width = Decimal::from((right - left) as u32);

        let buy_buckets = self.price_buckets(&order_flow_state.buys, area.height);
        let sell_buckets = self.price_buckets(&order_flow_state.sells, area.height);

        let Some(max_val) = self.depth_range(&buy_buckets, &sell_buckets) else {
            return;
        };

        let buy_color = self.color_schema.volume_buy;
        let sell_color = self.color_schema.volume_sell;
        self.fill_depth_bars(&buy_buckets, max_val, max_width, left, area.top, buy_color);
        self.fill_depth_bars(
            &sell_buckets,
            max_val,
            max_width,
            left,
            area.top,
            sell_color,
        );
    }

    pub(super) fn draw_order_flow_balance(&mut self, balance: Decimal) {
        let area = self.layout.order_flow_area;
        let height = self.layout.volume_height;

        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - height) as f32,
            area.width as f32,
            height as f32,
            &Source::Solid(self.color_schema.background.into()),
            &DrawOptions::new(),
        );

        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - height) as f32,
            area.width as f32 - 1_f32,
            1.,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        self.dt.fill_rect(
            (area.left + (area.width / 2)) as f32,
            (area.top + area.height - height) as f32,
            1.,
            height as f32 - 6_f32,
            &Source::Solid(self.color_schema.border.into()),
            &DrawOptions::new(),
        );

        let width = (area.width - 2) as f32 * balance.to_f32().unwrap();
        self.dt.fill_rect(
            area.left as f32,
            (area.top + area.height - 5) as f32,
            width - 1_f32,
            5.,
            &Source::Solid(self.color_schema.bid_bar.into()),
            &DrawOptions::new(),
        );
        self.dt.fill_rect(
            area.left as f32 + width + 1_f32,
            (area.top + area.height - 5) as f32,
            area.width as f32 - width - 3_f32,
            5.,
            &Source::Solid(self.color_schema.ask_bar.into()),
            &DrawOptions::new(),
        );

        let limit = (height - 8) / 3;
        for (i, bal) in self.balance.iter().enumerate().take(limit as usize) {
            if let Some(bal) = bal {
                let width = area.width as f32 * bal.to_f32().unwrap();
                let color = if *bal > (Decimal::from_str("0.5").unwrap()) {
                    self.color_schema.bid_bar
                } else {
                    self.color_schema.ask_bar
                };
                self.dt.fill_rect(
                    area.left as f32 + width - 1_f32,
                    (area.top + area.height) as f32 - 8_f32 - (i as f32 * 3.0),
                    3_f32,
                    2.,
                    &Source::Solid(color.into()),
                    &DrawOptions::new(),
                );
            }
        }
    }
}
