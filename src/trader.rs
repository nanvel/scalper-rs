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

    fn get_work_size(&self) -> Option<Decimal> {
        self.single_size()
            .map(|size| size * Decimal::from(self.get_size_multiplier()))
    }

    pub fn market_buy(&self) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        self.get_work_size().map(|size| NewOrder {
            order_type: OrderType::Market,
            order_side: OrderSide::Buy,
            quantity: size,
            price: None,
            reduce_only: false,
        })
    }

    pub fn market_sell(&self) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        self.get_work_size().map(|size| NewOrder {
            order_type: OrderType::Market,
            order_side: OrderSide::Sell,
            quantity: size,
            price: None,
            reduce_only: false,
        })
    }

    pub fn limit(&self, price: Decimal) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(bid) = self.bid {
            self.get_work_size().map(|size| NewOrder {
                order_type: OrderType::Limit,
                order_side: if price < bid {
                    OrderSide::Buy
                } else {
                    OrderSide::Sell
                },
                quantity: size,
                price: Some(price),
                reduce_only: false,
            })
        } else {
            None
        }
    }

    pub fn stop(&self, price: Decimal) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(bid) = self.bid {
            self.get_work_size().map(|size| NewOrder {
                order_type: OrderType::Stop,
                order_side: if price < bid {
                    OrderSide::Sell
                } else {
                    OrderSide::Buy
                },
                quantity: size,
                price: Some(price),
                reduce_only: false,
            })
        } else {
            None
        }
    }

    pub fn flat(&self) -> Option<NewOrder> {
        let balance = self.orders.base_balance();
        if balance != Decimal::ZERO {
            if balance > Decimal::ZERO {
                Some(NewOrder {
                    order_type: OrderType::Market,
                    order_side: OrderSide::Sell,
                    quantity: balance,
                    price: None,
                    reduce_only: true,
                })
            } else {
                Some(NewOrder {
                    order_type: OrderType::Market,
                    order_side: OrderSide::Buy,
                    quantity: -balance,
                    price: None,
                    reduce_only: true,
                })
            }
        } else {
            None
        }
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
                &format!("f{}", i),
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
                &format!("f{}", i),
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
    fn flat_long_is_reduce_only_sell() {
        let t = trader_with(&[(OrderSide::Buy, "2")]);
        let o = t.flat().unwrap();
        assert_eq!(o.order_type, OrderType::Market);
        assert!(matches!(o.order_side, OrderSide::Sell));
        assert_eq!(o.quantity, dec("2"));
        assert!(o.reduce_only);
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
    fn flat_allowed_when_offline() {
        let mut t = trader_with(&[(OrderSide::Buy, "1")]);
        t.set_market(Some(dec("100")), Some(dec("101")), false);
        assert!(t.flat().is_some());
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
