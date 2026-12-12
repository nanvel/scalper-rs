use crate::models::{NewOrder, Order, OrderSide, OrderType, Orders, Symbol};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

pub struct Trader {
    symbol: Symbol,
    orders: Orders,
    size_multiplier_options: [usize; 4],
    size_multiplier_index: usize,
    pub size_quote: Decimal,
    size_base: Option<Decimal>,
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
            size_base: None,
            bid: None,
            ask: None,
            online: false,
            sl_pnl,
        }
    }

    fn get_single_size(&mut self) -> Option<Decimal> {
        if let Some(size_base) = self.size_base {
            return Some(size_base);
        }

        if let Some(bid) = self.bid {
            let single_size = self.symbol.tune_quantity(self.size_quote / bid, bid);
            self.size_base = Some(single_size);
            Some(single_size)
        } else {
            None
        }
    }

    fn get_work_size(&mut self) -> Option<Decimal> {
        if let Some(size) = self.get_single_size() {
            Some(size * Decimal::from(self.get_size_multiplier()))
        } else {
            None
        }
    }

    pub fn market_buy(&mut self) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(size) = self.get_work_size() {
            Some(NewOrder {
                order_type: OrderType::Market,
                order_side: OrderSide::Buy,
                quantity: size,
                price: None,
                reduce_only: false,
            })
        } else {
            None
        }
    }

    pub fn market_sell(&mut self) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(size) = self.get_work_size() {
            Some(NewOrder {
                order_type: OrderType::Market,
                order_side: OrderSide::Sell,
                quantity: size,
                price: None,
                reduce_only: false,
            })
        } else {
            None
        }
    }

    pub fn limit(&mut self, price: Decimal) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(bid) = self.bid {
            if let Some(size) = self.get_work_size() {
                Some(NewOrder {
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
        } else {
            None
        }
    }

    pub fn stop(&mut self, price: Decimal) -> Option<NewOrder> {
        if !self.online {
            return None;
        }
        if let Some(bid) = self.bid {
            if let Some(size) = self.get_work_size() {
                Some(NewOrder {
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

    pub fn get_last_closed_order(&self) -> Option<&Order> {
        self.orders.last_closed()
    }

    pub fn set_size_multiplier_index(&mut self, index: usize) {
        self.size_multiplier_index = index;
    }

    pub fn get_lots(&self) -> f64 {
        if let Some(single_size) = self.size_base {
            (self.orders.base_balance() / single_size)
                .round()
                .to_f64()
                .unwrap()
        } else {
            0_f64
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

    fn trader_with(fills: &[(OrderSide, &str)]) -> Trader {
        let mut t = Trader::new(symbol(), Orders::new(), [1, 2, 3, 4], dec("100"), None);
        for (i, (side, qty)) in fills.iter().enumerate() {
            let mut o = order(&format!("f{}", i), side.clone(), OrderStatus::Filled, qty, false);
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
}
