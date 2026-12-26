use crate::models::{NewOrder, Order, OrderSide, OrderType, Orders, Symbol};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

pub struct Trader {
    symbol: Symbol,
    orders: Orders,
    size_multiplier_options: [usize; 4],
    size_multiplier_index: usize,
    pub size_quote: Decimal,
    pub bid: Option<Decimal>,
    pub ask: Option<Decimal>,
    online: bool,
    sl_pnl: Option<Decimal>,
}

impl Trader {
    pub fn new(
        symbol: Symbol,
        orders: Orders,
        size_multiplier_options: [usize; 4],
        size_quote: Decimal,
        sl_pnl: Option<Decimal>,
    ) -> Self {
        Trader {
            symbol,
            orders,
            size_multiplier_options,
            size_multiplier_index: 0,
            size_quote,
            bid: None,
            ask: None,
            online: false,
            sl_pnl,
        }
    }

    /// One lot in base currency, worth about `size_quote` at the current bid.
    fn single_size(&self) -> Option<Decimal> {
        let bid = self.bid?;
        Some(self.symbol.tune_quantity(self.size_quote / bid, bid))
    }

    /// One order's quantity: the selected number of lots at the current price.
    fn work_size(&self) -> Option<Decimal> {
        self.single_size()
            .map(|size| size * Decimal::from(self.get_size_multiplier()))
    }

    /// The part of the position an order of this type and side can still close.
    ///
    /// Open orders of the same type and side already cover their part; other types don't
    /// count, so a stop and a take-profit can both cover the whole position.
    fn left_to_close(&self, order_type: &OrderType, side: &OrderSide) -> Decimal {
        let position = self.get_position();
        let closable = match side {
            OrderSide::Sell => position,
            OrderSide::Buy => -position,
        };
        let covered: Decimal = self
            .orders
            .open()
            .into_iter()
            .filter(|o| o.order_type == *order_type && o.order_side == *side)
            .map(|o| o.quantity - o.executed_quantity)
            .sum();
        (closable - covered).max(Decimal::ZERO)
    }

    /// An order of one size. Against the position it closes everything that is left,
    /// unless that is more than two sizes: a lot is a fixed quote value, so its quantity
    /// drifts with the price, and closing by size would leave a rest smaller than a size.
    fn lot_order(
        &self,
        order_type: OrderType,
        order_side: OrderSide,
        price: Option<Decimal>,
    ) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        let bid = self.bid?;
        let size = self.work_size()?;
        let left = self.left_to_close(&order_type, &order_side);
        let closes = left > Decimal::ZERO && left <= size * Decimal::TWO;
        let quantity = if closes { left } else { size };
        // Below the minimum notional only reduce-only orders are accepted.
        let notional = quantity * price.unwrap_or(bid).min(bid);
        let reduce_only = closes && notional < self.symbol.min_notional;
        Some(NewOrder {
            order_type,
            order_side,
            quantity,
            price,
            reduce_only,
        })
    }

    pub fn market_buy(&self) -> Option<NewOrder> {
        self.lot_order(OrderType::Market, OrderSide::Buy, None)
    }

    pub fn market_sell(&self) -> Option<NewOrder> {
        self.lot_order(OrderType::Market, OrderSide::Sell, None)
    }

    pub fn limit(&self, price: Decimal) -> Option<NewOrder> {
        let side = if price < self.bid? {
            OrderSide::Buy
        } else {
            OrderSide::Sell
        };
        self.lot_order(OrderType::Limit, side, Some(price))
    }

    pub fn stop(&self, price: Decimal) -> Option<NewOrder> {
        let side = if price < self.bid? {
            OrderSide::Sell
        } else {
            OrderSide::Buy
        };
        self.lot_order(OrderType::Stop, side, Some(price))
    }

    pub fn reverse(&self) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        let balance = self.orders.base_balance();
        if balance != Decimal::ZERO {
            if balance > Decimal::ZERO {
                Some(NewOrder {
                    order_type: OrderType::Market,
                    order_side: OrderSide::Sell,
                    quantity: balance * Decimal::from(2),
                    price: None,
                    reduce_only: false,
                })
            } else {
                Some(NewOrder {
                    order_type: OrderType::Market,
                    order_side: OrderSide::Buy,
                    quantity: -balance * Decimal::from(2),
                    price: None,
                    reduce_only: false,
                })
            }
        } else {
            None
        }
    }

    pub fn consume_order(&mut self, order: Order) -> bool {
        self.orders.consume(order)
    }

    pub fn get_pnl(&self) -> Decimal {
        self.orders.pnl(self.bid, self.ask)
    }

    pub fn get_commission(&self) -> Decimal {
        self.orders.commission()
    }

    pub fn get_open_orders(&self) -> Vec<&Order> {
        // sorted by distance to price
        let mut orders = self.orders.open();
        if let Some(bid) = self.bid {
            orders.sort_by(|a, b| {
                let dist_a = (a.price - bid).abs();
                let dist_b = (b.price - bid).abs();
                dist_a.cmp(&dist_b)
            });
            orders
        } else {
            orders
        }
    }

    pub fn get_order(&self, id: &str) -> Option<&Order> {
        self.orders.get(id)
    }

    /// Signed position in base currency: positive when long, negative when short.
    pub fn get_position(&self) -> Decimal {
        self.orders.base_balance()
    }

    /// Average entry price of the open position, or `None` when flat.
    pub fn get_average_entry(&self) -> Option<Decimal> {
        self.orders.average_entry()
    }

    /// Price the open position would close at now: the bid for a long, the ask for a short.
    fn exit_price(&self) -> Option<Decimal> {
        let position = self.get_position();
        if position > Decimal::ZERO {
            self.bid
        } else if position < Decimal::ZERO {
            self.ask
        } else {
            None
        }
    }

    /// Unrealised PnL of the open position in quote currency, valued at the exit price.
    pub fn get_unrealized_pnl(&self) -> Option<Decimal> {
        let entry = self.get_average_entry()?;
        Some((self.exit_price()? - entry) * self.get_position())
    }

    /// Unrealised PnL of the open position in ticks of price movement.
    pub fn get_unrealized_ticks(&self) -> Option<Decimal> {
        let entry = self.get_average_entry()?;
        let ticks = (self.exit_price()? - entry) / self.symbol.tick_size;
        Some(if self.get_position() < Decimal::ZERO {
            -ticks
        } else {
            ticks
        })
    }

    pub fn get_last_closed_order(&self) -> Option<&Order> {
        self.orders.last_closed()
    }

    pub fn set_size_multiplier_index(&mut self, index: usize) {
        self.size_multiplier_index = index;
    }

    pub fn get_lots(&self) -> f64 {
        match self.single_size() {
            Some(single_size) if !single_size.is_zero() => (self.orders.base_balance()
                / single_size)
                .round()
                .to_f64()
                .unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn get_size_multiplier(&self) -> usize {
        self.size_multiplier_options[self.size_multiplier_index]
    }

    /// Updates the market view. Missing prices keep the last known value.
    pub fn set_market(&mut self, bid: Option<Decimal>, ask: Option<Decimal>, online: bool) {
        if bid.is_some() {
            self.bid = bid;
        }
        if ask.is_some() {
            self.ask = ask;
        }
        self.online = online;
    }

    /// Whether market data is live. Orders that open or grow a position are refused while offline.
    pub fn is_online(&self) -> bool {
        self.online
    }

    /// True when the stop-loss PnL limit is crossed on live market data.
    pub fn sl_breached(&self) -> bool {
        match self.sl_pnl {
            Some(sl_pnl) => self.online && self.get_pnl() < -sl_pnl.abs(),
            None => false,
        }
    }

    pub fn get_sl_price(&self) -> Option<Decimal> {
        if let Some(sl_pnl) = self.sl_pnl {
            self.orders.price_at_pnl(sl_pnl)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::orders::tests::{dec, order};
    use crate::models::{OrderStatus, OrderType};

    pub(crate) fn symbol() -> Symbol {
        Symbol {
            slug: "BTCUSDT".to_string(),
            tick_size: dec("0.1"),
            step_size: dec("0.001"),
            min_notional: dec("5"),
        }
    }

    fn trader_with_fills(fills: &[(OrderSide, &str, &str)]) -> Trader {
        let mut t = Trader::new(symbol(), Orders::new(), [1, 2, 3, 4], dec("100"), None);
        for (i, (side, qty, price)) in fills.iter().enumerate() {
            let mut o = order(
                &format!("f{i}"),
                side.clone(),
                OrderStatus::Filled,
                qty,
                false,
            );
            o.quantity = dec(qty);
            o.average_price = dec(price);
            o.timestamp = crate::models::Timestamp::from_seconds(i as u64);
            t.consume_order(o);
        }
        t
    }

    fn trader_with(fills: &[(OrderSide, &str)]) -> Trader {
        let mut t = Trader::new(symbol(), Orders::new(), [1, 2, 3, 4], dec("100"), None);
        for (i, (side, qty)) in fills.iter().enumerate() {
            let mut o = order(
                &format!("f{i}"),
                side.clone(),
                OrderStatus::Filled,
                qty,
                false,
            );
            o.quantity = dec(qty);
            t.consume_order(o);
        }
        t.set_market(Some(dec("100")), Some(dec("101")), true);
        t
    }

    #[test]
    fn reverse_is_not_reduce_only() {
        let t = trader_with(&[(OrderSide::Buy, "2")]);
        let o = t.reverse().unwrap();
        assert_eq!(o.quantity, dec("4"));
        assert!(!o.reduce_only);
    }

    #[test]
    fn opening_orders_blocked_when_offline() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        t.set_market(Some(dec("100")), Some(dec("101")), false);
        assert!(t.market_buy().is_none());
        assert!(t.market_sell().is_none());
        assert!(t.limit(dec("99")).is_none());
        assert!(t.stop(dec("99")).is_none());
        assert!(t.reverse().is_none());
    }

    #[test]
    fn sl_not_breached_when_offline() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        t.sl_pnl = Some(dec("-1"));
        t.set_market(Some(dec("98")), Some(dec("99")), false);
        assert!(!t.sl_breached());
    }

    #[test]
    fn sl_breached_when_pnl_below_limit() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        t.sl_pnl = Some(dec("-1"));
        t.set_market(Some(dec("98")), Some(dec("99")), true);
        assert!(t.sl_breached());
    }

    #[test]
    fn lot_size_follows_price() {
        let mut t = trader_with(&[]);
        assert_eq!(t.market_buy().unwrap().quantity, dec("1"));
        t.set_market(Some(dec("200")), Some(dec("201")), true);
        assert_eq!(t.market_buy().unwrap().quantity, dec("0.5"));
    }

    /// One lot (2036) bought at 0.04912, with the price since risen so a lot is 2028.
    fn long_one_lot_after_rise() -> Trader {
        let mut t = trader_with(&[(OrderSide::Buy, "2036")]);
        t.symbol.step_size = dec("1");
        t.symbol.tick_size = dec("0.00001");
        t.set_market(Some(dec("0.0493")), Some(dec("0.04931")), true);
        t
    }

    fn open_order(id: &str, order_type: OrderType, side: OrderSide, qty: &str) -> Order {
        let mut o = order(id, side, OrderStatus::Pending, "0", false);
        o.order_type = order_type;
        o.quantity = dec(qty);
        o
    }

    #[test]
    fn closing_one_lot_after_price_moved_closes_whole_position() {
        let t = long_one_lot_after_rise();
        assert_eq!(t.limit(dec("0.0494")).unwrap().quantity, dec("2036"));
        assert_eq!(t.stop(dec("0.0480")).unwrap().quantity, dec("2036"));
        assert_eq!(t.market_sell().unwrap().quantity, dec("2036"));
        // Adding to the position is still one lot at the current price.
        assert_eq!(t.market_buy().unwrap().quantity, dec("2028"));
    }

    #[test]
    fn closing_short_after_price_fell_does_not_overshoot_or_leave_a_rest() {
        let mut t = trader_with(&[(OrderSide::Sell, "1")]);
        t.set_market(Some(dec("98")), Some(dec("98.1")), true);
        assert_eq!(t.limit(dec("97")).unwrap().quantity, dec("1"));
        t.set_market(Some(dec("102")), Some(dec("102.1")), true);
        assert_eq!(t.limit(dec("101")).unwrap().quantity, dec("1"));
    }

    #[test]
    fn more_than_two_sizes_left_closes_one_size() {
        let t = trader_with(&[(OrderSide::Buy, "2.001")]);
        assert_eq!(t.market_sell().unwrap().quantity, dec("1"));
        let t = trader_with(&[(OrderSide::Sell, "2.001")]);
        assert_eq!(t.market_buy().unwrap().quantity, dec("1"));
    }

    #[test]
    fn up_to_two_sizes_left_closes_everything() {
        for position in ["2", "1.5", "1", "0.2"] {
            let t = trader_with(&[(OrderSide::Buy, position)]);
            assert_eq!(t.market_sell().unwrap().quantity, dec(position));
            assert_eq!(t.limit(dec("101")).unwrap().quantity, dec(position));
            assert_eq!(t.stop(dec("99")).unwrap().quantity, dec(position));
        }
    }

    #[test]
    fn up_to_two_sizes_left_closes_everything_for_shorts() {
        for position in ["2", "1.5", "1", "0.2", "0.04"] {
            let t = trader_with(&[(OrderSide::Sell, position)]);
            // A buy limit sits below the price, a buy stop above it.
            for o in [t.market_buy(), t.limit(dec("99")), t.stop(dec("101"))] {
                let o = o.unwrap();
                assert_eq!(o.order_side, OrderSide::Buy);
                assert_eq!(o.quantity, dec(position));
                // Only 0.04 (worth 4) is below the minimum notional of 5.
                assert_eq!(o.reduce_only, position == "0.04");
            }
            // Adding to the short is a normal size.
            assert_eq!(t.market_sell().unwrap().quantity, dec("1"));
        }
    }

    #[test]
    fn open_buys_cover_their_part_of_a_short() {
        let mut t = trader_with(&[(OrderSide::Sell, "2.5")]);
        assert_eq!(t.limit(dec("99")).unwrap().quantity, dec("1"));
        t.consume_order(open_order("a", OrderType::Limit, OrderSide::Buy, "1"));
        assert_eq!(t.limit(dec("98")).unwrap().quantity, dec("1.5"));
        assert_eq!(t.stop(dec("102")).unwrap().quantity, dec("1"));
    }

    #[test]
    fn size_includes_the_multiplier() {
        let mut t = trader_with(&[(OrderSide::Buy, "5")]);
        t.set_size_multiplier_index(1);
        assert_eq!(t.market_sell().unwrap().quantity, dec("2"));
        t.set_size_multiplier_index(2);
        assert_eq!(t.market_sell().unwrap().quantity, dec("5"));
    }

    #[test]
    fn fully_covered_position_gets_a_normal_size() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        t.consume_order(open_order("a", OrderType::Limit, OrderSide::Sell, "1"));
        assert_eq!(t.limit(dec("102")).unwrap().quantity, dec("1"));
    }

    #[test]
    fn last_scaled_out_limit_takes_the_rest() {
        let mut t = long_one_lot_after_rise();
        t.consume_order(crate::test_support::filled("more", OrderSide::Buy, "2036"));
        t.consume_order(crate::test_support::filled("rest", OrderSide::Buy, "8"));
        assert_eq!(t.limit(dec("0.0494")).unwrap().quantity, dec("2028"));
        t.consume_order(open_order("a", OrderType::Limit, OrderSide::Sell, "2028"));
        assert_eq!(t.limit(dec("0.0495")).unwrap().quantity, dec("2052"));
    }

    #[test]
    fn take_profit_ignores_the_stop_covering_the_same_position() {
        let mut t = long_one_lot_after_rise();
        t.consume_order(open_order(
            "algo-1",
            OrderType::Stop,
            OrderSide::Sell,
            "2036",
        ));
        assert_eq!(t.limit(dec("0.0494")).unwrap().quantity, dec("2036"));
    }

    #[test]
    fn close_below_min_notional_is_reduce_only() {
        // Binance only accepts orders below the minimum notional when they are reduce-only.
        let t = trader_with(&[(OrderSide::Buy, "0.04")]);
        for o in [t.market_sell(), t.limit(dec("101")), t.stop(dec("99"))] {
            let o = o.unwrap();
            assert_eq!(o.quantity, dec("0.04"));
            assert!(o.reduce_only);
        }
        let t = trader_with(&[(OrderSide::Buy, "1")]);
        assert!(!t.market_sell().unwrap().reduce_only);
        assert!(!t.market_buy().unwrap().reduce_only);
    }

    #[test]
    fn get_lots_uses_current_price() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        assert_eq!(t.get_lots(), 1.0);
        t.set_market(Some(dec("200")), Some(dec("201")), true);
        assert_eq!(t.get_lots(), 2.0);
    }

    #[test]
    fn flat_has_no_entry_or_unrealized_pnl() {
        let t = trader_with(&[]);
        assert_eq!(t.get_position(), Decimal::ZERO);
        assert_eq!(t.get_average_entry(), None);
        assert_eq!(t.get_unrealized_pnl(), None);
        assert_eq!(t.get_unrealized_ticks(), None);
    }

    #[test]
    fn long_unrealized_pnl_uses_bid() {
        let mut t =
            trader_with_fills(&[(OrderSide::Buy, "1", "100"), (OrderSide::Buy, "1", "102")]);
        t.set_market(Some(dec("103")), Some(dec("103.1")), true);
        assert_eq!(t.get_average_entry(), Some(dec("101")));
        assert_eq!(t.get_unrealized_pnl(), Some(dec("4")));
        assert_eq!(t.get_unrealized_ticks(), Some(dec("20")));
    }

    #[test]
    fn short_unrealized_pnl_uses_ask() {
        let mut t = trader_with_fills(&[(OrderSide::Sell, "2", "100")]);
        t.set_market(Some(dec("100.9")), Some(dec("101")), true);
        assert_eq!(t.get_position(), dec("-2"));
        assert_eq!(t.get_unrealized_pnl(), Some(dec("-2")));
        assert_eq!(t.get_unrealized_ticks(), Some(dec("-10")));
    }

    #[test]
    fn unrealized_pnl_needs_market_data() {
        let t = trader_with_fills(&[(OrderSide::Buy, "1", "100")]);
        assert_eq!(t.get_average_entry(), Some(dec("100")));
        assert_eq!(t.get_unrealized_pnl(), None);
    }
}
