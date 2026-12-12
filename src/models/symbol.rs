use rust_decimal::Decimal;

#[derive(Debug, Clone)]
pub struct Symbol {
    pub slug: String,
    pub tick_size: Decimal,
    pub step_size: Decimal,
    pub min_notional: Decimal,
}

impl Symbol {
    /// Rounds `quantity` down to a multiple of the step size (at least one step),
    /// then up to the smallest step multiple that meets the minimum notional at `price`.
    pub fn tune_quantity(&self, quantity: Decimal, price: Decimal) -> Decimal {
        let step = self.step_size;
        let qty = ((quantity / step).floor() * step).max(step);
        if price > Decimal::ZERO && qty * price < self.min_notional {
            (self.min_notional / price / step).ceil() * step
        } else {
            qty
        }
    }

    /// Fails if the exchange returned a symbol the app cannot size orders or draw prices for.
    pub fn validate(&self) -> Result<(), String> {
        if self.tick_size <= Decimal::ZERO {
            return Err(format!(
                "{}: invalid tick_size {} (missing PRICE_FILTER?)",
                self.slug, self.tick_size
            ));
        }
        if self.step_size <= Decimal::ZERO {
            return Err(format!(
                "{}: invalid step_size {} (missing LOT_SIZE?)",
                self.slug, self.step_size
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn sym(tick: &str, step: &str, min_notional: &str) -> Symbol {
        Symbol {
            slug: "TEST".to_string(),
            tick_size: dec(tick),
            step_size: dec(step),
            min_notional: dec(min_notional),
        }
    }

    #[test]
    fn rounds_down_to_decimal_step() {
        let s = sym("0.1", "0.001", "5");
        assert_eq!(
            s.tune_quantity(dec("0.0023456"), dec("50000")),
            dec("0.002")
        );
    }

    #[test]
    fn rounds_down_to_half_step() {
        let s = sym("0.01", "0.5", "0");
        assert_eq!(s.tune_quantity(dec("1.7"), dec("10")), dec("1.5"));
    }

    #[test]
    fn rounds_down_to_integer_step() {
        let s = sym("0.0001", "5", "0");
        assert_eq!(s.tune_quantity(dec("23"), dec("1")), dec("20"));
    }

    #[test]
    fn min_notional_rounds_up() {
        let s = sym("0.01", "0.001", "5");
        assert_eq!(s.tune_quantity(dec("0.001"), dec("3000")), dec("0.002"));
    }

    #[test]
    fn tiny_quantity_becomes_one_step() {
        let s = sym("0.0001", "0.001", "0");
        assert_eq!(s.tune_quantity(dec("0.0000001"), dec("1")), dec("0.001"));
    }

    #[test]
    fn validate_rejects_zero_tick() {
        let err = sym("0", "0.001", "5").validate().unwrap_err();
        assert!(err.contains("TEST") && err.contains("tick_size"), "{}", err);
    }

    #[test]
    fn validate_rejects_zero_step() {
        let err = sym("0.1", "0", "5").validate().unwrap_err();
        assert!(err.contains("TEST") && err.contains("step_size"), "{}", err);
    }
}
