use super::color_schema::Theme;
use crate::exchanges::ExchangeKind;
use anyhow::Context;
use clap::Parser;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub exchange: ExchangeKind,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default = "default_width")]
    pub window_width: usize,
    #[serde(default = "default_height")]
    pub window_height: usize,

    pub binance_access_key: Option<String>,
    pub binance_secret_key: Option<String>,

    #[serde(default = "default_size")]
    pub lot_size: Decimal,
    #[serde(default = "default_mult_1")]
    pub lot_mult_1: usize,
    #[serde(default = "default_mult_2")]
    pub lot_mult_2: usize,
    #[serde(default = "default_mult_3")]
    pub lot_mult_3: usize,
    #[serde(default = "default_mult_4")]
    pub lot_mult_4: usize,

    pub sl_pnl: Option<Decimal>,

    /// Commission rate for LIMIT (maker) orders, e.g. 0.0002 = 0.02%.
    #[serde(default = "default_maker_fee")]
    pub maker_fee: Decimal,
    /// Commission rate for MARKET and STOP (taker) orders, e.g. 0.0005 = 0.05%.
    #[serde(default = "default_taker_fee")]
    pub taker_fee: Decimal,

    #[serde(default)]
    pub sound: bool,

    #[serde(default)]
    pub cleanup_on_shutdown: bool,
}

#[derive(Parser, Debug)]
#[command(about = "Scalper")]
struct Cli {
    #[arg(index = 1)]
    symbol: String,
    #[arg(long, value_enum)]
    exchange: Option<ExchangeKind>,
    #[arg(long)]
    theme: Option<String>,
    #[arg(long)]
    lot_size: Option<Decimal>,
    #[arg(long)]
    sl_pnl: Option<Decimal>,
}

fn default_size() -> Decimal {
    Decimal::from(100)
}

fn default_mult_1() -> usize {
    1
}

fn default_mult_2() -> usize {
    2
}

fn default_mult_3() -> usize {
    5
}

fn default_mult_4() -> usize {
    10
}

fn default_maker_fee() -> Decimal {
    Decimal::new(2, 4)
}

fn default_taker_fee() -> Decimal {
    Decimal::new(5, 4)
}

fn default_width() -> usize {
    800
}

fn default_height() -> usize {
    600
}

impl Config {
    pub fn load() -> anyhow::Result<Self> {
        let config_path = Self::config_path()?;

        let contents = match fs::read_to_string(&config_path) {
            Ok(c) => c,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to read config file at {}", config_path.display())
                });
            }
        };

        let mut config: Config = toml::from_str(&contents)
            .with_context(|| format!("Failed to parse config file at {}", config_path.display()))?;

        let cli_overrides = Cli::parse();
        config.symbol = cli_overrides.symbol.clone();
        if let Some(exchange) = cli_overrides.exchange {
            config.exchange = exchange;
        }
        if let Some(lot_size) = cli_overrides.lot_size {
            config.lot_size = lot_size;
        }
        if let Some(sl_pnl) = cli_overrides.sl_pnl {
            config.sl_pnl = Some(sl_pnl);
        }
        if let Some(sl_pnl) = config.sl_pnl
            && sl_pnl > Decimal::ZERO
        {
            config.sl_pnl = Some(-sl_pnl);
        }
        if let Some(theme) = cli_overrides.theme {
            config.theme = match theme.to_lowercase().as_str() {
                "light" => Theme::Light,
                "auto" => Theme::Auto,
                _ => Theme::Dark,
            };
        }

        Ok(config)
    }

    /// Rejects values that would make the app send invalid orders.
    pub fn validate(&self) -> Result<(), String> {
        if self.lot_size <= Decimal::ZERO {
            return Err(format!("lot_size must be > 0, got {}", self.lot_size));
        }
        for (name, mult) in [
            ("lot_mult_1", self.lot_mult_1),
            ("lot_mult_2", self.lot_mult_2),
            ("lot_mult_3", self.lot_mult_3),
            ("lot_mult_4", self.lot_mult_4),
        ] {
            if mult < 1 {
                return Err(format!("{} must be >= 1, got {}", name, mult));
            }
        }
        let max_fee = Decimal::new(1, 2);
        for (name, fee) in [("maker_fee", self.maker_fee), ("taker_fee", self.taker_fee)] {
            if fee < Decimal::ZERO || fee >= max_fee {
                return Err(format!("{} must be in [0, 0.01), got {}", name, fee));
            }
        }
        Ok(())
    }

    fn config_path() -> anyhow::Result<PathBuf> {
        let home = dirs::home_dir().context("No home directory.")?;
        Ok(home.join(".scalper-rs").join("config"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn parse(s: &str) -> Config {
        toml::from_str::<Config>(s).unwrap()
    }

    #[test]
    fn fees_default_when_missing() {
        let c = parse("");
        assert_eq!(c.maker_fee, Decimal::from_str("0.0002").unwrap());
        assert_eq!(c.taker_fee, Decimal::from_str("0.0005").unwrap());
    }

    #[test]
    fn validate_rejects_zero_multiplier() {
        assert!(parse("lot_mult_2 = 0").validate().is_err());
    }

    #[test]
    fn validate_rejects_non_positive_lot_size() {
        assert!(parse("lot_size = 0").validate().is_err());
    }

    #[test]
    fn validate_rejects_huge_fee() {
        assert!(parse("taker_fee = 0.5").validate().is_err());
    }

    #[test]
    fn lot_settings_default_when_missing() {
        let c = parse("");
        assert_eq!(c.lot_size, Decimal::from(100));
        assert_eq!(
            [c.lot_mult_1, c.lot_mult_2, c.lot_mult_3, c.lot_mult_4],
            [1, 2, 5, 10]
        );
    }

    #[test]
    fn legacy_gateio_keys_are_ignored() {
        let c = parse("gateio_access_key = \"a\"\ngateio_secret_key = \"b\"");
        assert!(c.validate().is_ok());
    }

    #[test]
    fn exchange_defaults_to_usd_futures() {
        assert_eq!(parse("").exchange, ExchangeKind::BinanceUsdFutures);
    }

    #[test]
    fn exchange_parses_snake_case_names() {
        assert_eq!(
            parse("exchange = 'binance_spot'").exchange,
            ExchangeKind::BinanceSpot
        );
        assert_eq!(
            parse("exchange = 'binance_us_spot'").exchange,
            ExchangeKind::BinanceUsSpot
        );
    }

    #[test]
    fn unknown_exchange_in_config_lists_valid_names() {
        let err = toml::from_str::<Config>("exchange = 'binance_futures'")
            .unwrap_err()
            .to_string();
        assert!(err.contains("binance_futures"), "{}", err);
        for name in ["binance_usd_futures", "binance_spot", "binance_us_spot"] {
            assert!(err.contains(name), "{}", err);
        }
    }

    #[test]
    fn cli_exchange_uses_the_same_names() {
        let cli =
            Cli::try_parse_from(["scalper", "BTCUSDT", "--exchange", "binance_us_spot"]).unwrap();
        assert_eq!(cli.exchange, Some(ExchangeKind::BinanceUsSpot));
    }

    #[test]
    fn unknown_exchange_on_cli_lists_valid_names() {
        let err = Cli::try_parse_from(["scalper", "BTCUSDT", "--exchange", "binance"])
            .unwrap_err()
            .to_string();
        for name in ["binance_usd_futures", "binance_spot", "binance_us_spot"] {
            assert!(err.contains(name), "{}", err);
        }
    }

    #[test]
    fn validate_accepts_defaults() {
        assert!(parse("").validate().is_ok());
    }
}
