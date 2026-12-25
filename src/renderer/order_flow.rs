use super::Renderer;
use crate::models::OrderFlowState;
use raqote::{DrawOptions, Source};
use rust_decimal::Decimal;

impl Renderer {
    pub(super) fn draw_order_flow(&mut self, order_flow_state: &OrderFlowState) {
        let area = self.layout.order_flow_area;

        self.dt.fill_rect(
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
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
}
