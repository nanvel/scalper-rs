use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExchangeError {
    #[error("Unknown exchange: {0}")]
    UnknownExchange(String),
}
