use crate::models::Timestamp;
use rust_decimal::Decimal;
use std::collections::VecDeque;
use std::fmt::Display;

#[derive(Debug, Clone, PartialEq)]
pub enum OrderSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OrderType {
    Limit,
    Market,
    Stop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OrderStatus {
    Pending,
    Filled,
    Canceled,
}

#[derive(Debug, Clone)]
pub struct NewOrder {
    pub order_type: OrderType,
    pub order_side: OrderSide,
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    /// Only reduce the current position, never open or increase one.
    pub reduce_only: bool,
}

impl NewOrder {
    /// Reduce-only market order that closes a signed `position`, or `None` when flat.
    pub fn close(position: Decimal) -> Option<Self> {
        if position.is_zero() {
            return None;
        }
        Some(NewOrder {
            order_type: OrderType::Market,
            order_side: if position > Decimal::ZERO {
                OrderSide::Sell
            } else {
                OrderSide::Buy
            },
            quantity: position.abs(),
            price: None,
            reduce_only: true,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Order {
    pub id: String,
    pub order_type: OrderType,
    pub order_side: OrderSide,
    pub order_status: OrderStatus,
    pub quantity: Decimal,
    pub executed_quantity: Decimal,
    pub price: Decimal,
    pub average_price: Decimal,
    pub commission: Decimal,
    pub timestamp: Timestamp,
    pub is_update: bool,
}

impl Display for Order {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Order {{ id: {}, type: {:?}, side: {:?}, status: {:?}, quantity: {}, executed_quantity: {}, price: {}, average_price: {}, commission: {}, timestamp: {} }}",
            self.id,
            self.order_type,
            self.order_side,
            self.order_status,
            self.quantity,
            self.executed_quantity,
            self.price,
            self.average_price,
            self.commission,
            self.timestamp
        )
    }
}

const MAX_ORPHANS: usize = 256;

pub struct Orders {
    orders: Vec<Order>,
    /// Updates for orders we don't know yet (e.g. a WebSocket fill that arrived
    /// before the REST response). Never counted in balance or PnL.
    orphans: VecDeque<Order>,
}

/// True when `new` carries newer information than `old`.
fn supersedes(new: &Order, old: &Order) -> bool {
    old.order_status == OrderStatus::Pending
        && (new.order_status != OrderStatus::Pending
            || new.executed_quantity >= old.executed_quantity)
}

impl Orders {
    pub fn new() -> Self {
        Self {
            orders: Vec::new(),
            orphans: VecDeque::new(),
        }
    }

    /// Returns `true` only when the stored order became `Filled`.
    pub fn consume(&mut self, order: Order) -> bool {
        if let Some(pos) = self.orders.iter().position(|o| o.id == order.id) {
            let stored = &self.orders[pos];
            if stored.order_status == OrderStatus::Pending && supersedes(&order, stored) {
                let is_filled = order.order_status == OrderStatus::Filled;
                self.orders[pos] = order;
                return is_filled;
            }
            return false;
        }

        let orphan_pos = self.orphans.iter().position(|o| o.id == order.id);

        if !order.is_update {
            let to_insert = match orphan_pos.and_then(|p| self.orphans.remove(p)) {
                Some(orphan) if supersedes(&orphan, &order) => orphan,
                _ => order,
            };
            let is_filled = to_insert.order_status == OrderStatus::Filled;
            self.orders.push(to_insert);
            return is_filled;
        }

        // An update for an order we don't know (yet). It may also belong to an order
        // created outside the app, so keep it aside and never count it.
        match orphan_pos {
            Some(p) => {
                if supersedes(&order, &self.orphans[p]) {
                    self.orphans[p] = order;
                }
            }
            None => {
                if self.orphans.len() >= MAX_ORPHANS {
                    self.orphans.pop_front();
                }
                self.orphans.push_back(order);
            }
        }
        false
    }

    pub fn get(&self, id: &str) -> Option<&Order> {
        self.orders.iter().find(|o| o.id == id)
    }

    pub fn base_balance(&self) -> Decimal {
        let mut balance = Decimal::ZERO;
        for order in &self.orders {
            match order.order_side {
                OrderSide::Buy => balance += order.executed_quantity,
                OrderSide::Sell => balance -= order.executed_quantity,
            }
        }
        balance
    }

    pub fn commission(&self) -> Decimal {
        let mut total = Decimal::ZERO;
        for order in &self.orders {
            total += order.commission;
        }
        total
    }

    pub fn pnl(&self, bid: Option<Decimal>, ask: Option<Decimal>) -> Decimal {
        let (Some(bid), Some(ask)) = (bid, ask) else {
            return Decimal::ZERO;
        };

        let mut spent = Decimal::ZERO;
        let mut received = Decimal::ZERO;
        let mut base_balance = Decimal::ZERO;
        for order in &self.orders {
            match order.order_side {
                OrderSide::Buy => {
                    spent += order.average_price * order.executed_quantity;
                    base_balance += order.executed_quantity;
                }
                OrderSide::Sell => {
                    received += order.average_price * order.executed_quantity;
                    base_balance -= order.executed_quantity;
                }
            }
        }
        if base_balance > Decimal::ZERO {
            received += bid * base_balance;
        } else if base_balance < Decimal::ZERO {
            spent += ask * -base_balance;
        }

        received - spent
    }

    pub fn open(&self) -> Vec<&Order> {
        self.orders
            .iter()
            .filter(|o| o.order_status == OrderStatus::Pending)
            .collect()
    }

    pub fn last_closed(&self) -> Option<&Order> {
        self.orders
            .iter()
            .filter(|o| {
                o.order_status != OrderStatus::Pending && o.executed_quantity > Decimal::ZERO
            })
            .max_by_key(|o| o.timestamp)
    }

    /// Average entry price of the open position, or `None` when flat.
    ///
    /// Fills are replayed in time order: adding to the position averages the entry,
    /// reducing it keeps the entry, and a fill that flips the side starts a new entry
    /// at that fill's price.
    pub fn average_entry(&self) -> Option<Decimal> {
        let mut fills: Vec<&Order> = self
            .orders
            .iter()
            .filter(|o| o.executed_quantity > Decimal::ZERO)
            .collect();
        fills.sort_by_key(|o| o.timestamp);

        let mut position = Decimal::ZERO;
        let mut entry = Decimal::ZERO;
        for fill in fills {
            let qty = match fill.order_side {
                OrderSide::Buy => fill.executed_quantity,
                OrderSide::Sell => -fill.executed_quantity,
            };
            let next = position + qty;
            if position.is_zero() || position.is_sign_positive() == qty.is_sign_positive() {
                entry = (entry * position.abs() + fill.average_price * qty.abs()) / next.abs();
            } else if !next.is_zero() && next.is_sign_positive() != position.is_sign_positive() {
                entry = fill.average_price;
            }
            position = next;
        }
        if position.is_zero() {
            None
        } else {
            Some(entry)
        }
    }

    pub fn price_at_pnl(&self, pnl: Decimal) -> Option<Decimal> {
        let base_balance = self.base_balance();
        if base_balance == Decimal::ZERO {
            return None;
        }

        let mut spent = Decimal::ZERO;
        let mut received = Decimal::ZERO;
        for order in &self.orders {
            match order.order_side {
                OrderSide::Buy => {
                    spent += order.average_price * order.executed_quantity;
                }
                OrderSide::Sell => {
                    received += order.average_price * order.executed_quantity;
                }
            }
        }

        Some((pnl - received + spent) / base_balance)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::str::FromStr;

    pub(crate) fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    pub(crate) fn order(
        id: &str,
        side: OrderSide,
        status: OrderStatus,
        exec: &str,
        is_update: bool,
    ) -> Order {
        Order {
            id: id.to_string(),
            order_type: OrderType::Limit,
            order_side: side,
            order_status: status,
            quantity: dec("1"),
            executed_quantity: dec(exec),
            price: dec("100"),
            average_price: dec("100"),
            commission: Decimal::ZERO,
            timestamp: Timestamp::from_seconds(0),
            is_update,
        }
    }

    #[test]
    fn consume_canceled_order_is_not_reported_as_filled() {
        let mut o = Orders::new();
        assert!(!o.consume(order("1", OrderSide::Buy, OrderStatus::Pending, "0", false)));
        assert!(!o.consume(order("1", OrderSide::Buy, OrderStatus::Canceled, "0", true)));
        assert!(o.open().is_empty());
    }

    #[test]
    fn canceled_partial_fill_counts_in_balance() {
        let mut o = Orders::new();
        o.consume(order("1", OrderSide::Buy, OrderStatus::Pending, "0", false));
        o.consume(order(
            "1",
            OrderSide::Buy,
            OrderStatus::Canceled,
            "0.4",
            true,
        ));
        assert_eq!(o.base_balance(), dec("0.4"));
        assert_eq!(o.last_closed().unwrap().id, "1");
    }

    #[test]
    fn ws_fill_before_rest_ack_is_not_lost() {
        let mut o = Orders::new();
        assert!(!o.consume(order("7", OrderSide::Buy, OrderStatus::Filled, "1", true)));
        assert!(o.consume(order("7", OrderSide::Buy, OrderStatus::Pending, "0", false)));
        assert_eq!(o.base_balance(), dec("1"));
        assert!(o.open().is_empty());
    }

    #[test]
    fn stale_pending_update_does_not_regress_partial_fill() {
        let mut o = Orders::new();
        o.consume(order(
            "1",
            OrderSide::Buy,
            OrderStatus::Pending,
            "0.5",
            false,
        ));
        o.consume(order(
            "1",
            OrderSide::Buy,
            OrderStatus::Pending,
            "0.2",
            true,
        ));
        assert_eq!(o.base_balance(), dec("0.5"));
    }

    #[test]
    fn updates_for_unknown_orders_are_not_counted() {
        let mut o = Orders::new();
        o.consume(order("1", OrderSide::Buy, OrderStatus::Filled, "1", true));
        assert_eq!(o.base_balance(), Decimal::ZERO);
        assert!(o.open().is_empty());
    }

    fn fill(id: &str, side: OrderSide, qty: &str, price: &str, ts: u64) -> Order {
        let mut o = order(id, side, OrderStatus::Filled, qty, false);
        o.quantity = dec(qty);
        o.average_price = dec(price);
        o.timestamp = Timestamp::from_seconds(ts);
        o
    }

    #[test]
    fn average_entry_is_none_when_flat() {
        let mut o = Orders::new();
        assert_eq!(o.average_entry(), None);
        o.consume(fill("1", OrderSide::Buy, "1", "100", 1));
        o.consume(fill("2", OrderSide::Sell, "1", "110", 2));
        assert_eq!(o.average_entry(), None);
    }

    #[test]
    fn average_entry_weights_adds() {
        let mut o = Orders::new();
        o.consume(fill("1", OrderSide::Buy, "1", "100", 1));
        o.consume(fill("2", OrderSide::Buy, "3", "104", 2));
        assert_eq!(o.average_entry(), Some(dec("103")));
    }

    #[test]
    fn average_entry_kept_on_reduce() {
        let mut o = Orders::new();
        o.consume(fill("1", OrderSide::Sell, "2", "100", 1));
        o.consume(fill("2", OrderSide::Sell, "2", "90", 2));
        o.consume(fill("3", OrderSide::Buy, "3", "80", 3));
        assert_eq!(o.average_entry(), Some(dec("95")));
    }

    #[test]
    fn average_entry_resets_on_flip() {
        let mut o = Orders::new();
        o.consume(fill("1", OrderSide::Buy, "1", "100", 1));
        o.consume(fill("2", OrderSide::Sell, "3", "105", 2));
        assert_eq!(o.average_entry(), Some(dec("105")));
    }

    #[test]
    fn average_entry_starts_fresh_after_flat() {
        let mut o = Orders::new();
        o.consume(fill("1", OrderSide::Buy, "1", "100", 1));
        o.consume(fill("2", OrderSide::Sell, "1", "110", 2));
        o.consume(fill("3", OrderSide::Buy, "1", "120", 3));
        assert_eq!(o.average_entry(), Some(dec("120")));
    }

    #[test]
    fn average_entry_replays_fills_in_time_order() {
        let mut o = Orders::new();
        // A limit placed first but filled last must not count as the opening fill.
        o.consume(fill("1", OrderSide::Sell, "1", "110", 5));
        o.consume(fill("2", OrderSide::Buy, "2", "100", 1));
        assert_eq!(o.average_entry(), Some(dec("100")));
    }

    #[test]
    fn average_entry_ignores_pending_without_fills() {
        let mut o = Orders::new();
        o.consume(fill("1", OrderSide::Buy, "1", "100", 1));
        o.consume(order("2", OrderSide::Buy, OrderStatus::Pending, "0", false));
        assert_eq!(o.average_entry(), Some(dec("100")));
    }

    #[test]
    fn orphans_are_bounded() {
        let mut o = Orders::new();
        for i in 0..300 {
            o.consume(order(
                &i.to_string(),
                OrderSide::Buy,
                OrderStatus::Filled,
                "1",
                true,
            ));
        }
        assert_eq!(o.orphans.len(), 256);
    }
}
