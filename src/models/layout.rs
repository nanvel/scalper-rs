/// The volume pane takes this share of the candles area, within the limits below.
const VOLUME_HEIGHT_PERCENT: i32 = 15;
const MIN_VOLUME_HEIGHT: i32 = 80;
const MAX_VOLUME_HEIGHT: i32 = 240;

#[derive(Copy, Clone, Debug)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub candles_area: Area,
    pub orders_area: Area,
    pub order_book_area: Area,
    pub order_flow_area: Area,
    pub status_area: Area,
    pub volume_height: i32,
}

impl Layout {
    pub fn new(width: i32, height: i32) -> Self {
        let dom_width = 100;
        let order_flow_width = 100;
        let status_height = 24;
        let orders_width = 50;

        let status_area = Area {
            left: 0,
            top: height - status_height,
            width,
            height: status_height,
        };

        let candles_area = Area {
            left: 0,
            top: 0,
            width: width - dom_width - order_flow_width - orders_width,
            height: height - status_height,
        };

        let volume_height = (candles_area.height * VOLUME_HEIGHT_PERCENT / 100)
            .clamp(MIN_VOLUME_HEIGHT, MAX_VOLUME_HEIGHT);

        let orders_area = Area {
            left: width - dom_width - order_flow_width - orders_width,
            top: 0,
            width: orders_width,
            height: height - status_height,
        };

        let order_book_area = Area {
            left: width - order_flow_width - dom_width,
            top: 0,
            width: dom_width,
            height: height - status_height,
        };

        let order_flow_area = Area {
            left: width - order_flow_width,
            top: 0,
            width: order_flow_width,
            height: height - status_height,
        };

        Self {
            width,
            height,
            candles_area,
            orders_area,
            order_book_area,
            order_flow_area,
            status_area,
            volume_height,
        }
    }

    /// Height of a point above the bottom of the volume pane, or `None` outside the pane.
    pub fn volume_px(&self, x: i32, y: i32) -> Option<i32> {
        let area = self.candles_area;
        let px = area.top + area.height - y;
        let inside = (area.left..area.left + area.width).contains(&x)
            && (1..=self.volume_height).contains(&px);
        inside.then_some(px)
    }

    pub fn center_px(&self) -> i32 {
        (self.candles_area.height - self.volume_height) / 2
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn volume_px_covers_only_the_volume_pane() {
        let layout = Layout::new(800, 600);
        assert_eq!(layout.volume_px(0, 575), Some(1));
        assert_eq!(layout.volume_px(549, 490), Some(86));
        assert_eq!(layout.volume_px(0, 489), None);
        assert_eq!(layout.volume_px(0, 576), None);
        assert_eq!(layout.volume_px(550, 500), None);
        assert_eq!(layout.volume_px(-1, 500), None);
    }

    #[test]
    fn volume_pane_grows_with_the_window() {
        let volume_height = |height| Layout::new(800, height).volume_height;
        assert_eq!(volume_height(300), 80);
        assert_eq!(volume_height(557), 80);
        assert_eq!(volume_height(1000), 146);
        assert_eq!(volume_height(1400), 206);
        assert_eq!(volume_height(3000), 240);
    }

    #[test]
    fn large_volume_pane_is_clickable_and_price_is_centered_above_it() {
        let layout = Layout::new(800, 1000);
        assert_eq!(layout.volume_px(0, 830), Some(146));
        assert_eq!(layout.volume_px(0, 829), None);
        assert_eq!(layout.center_px(), (976 - 146) / 2);
    }
}
