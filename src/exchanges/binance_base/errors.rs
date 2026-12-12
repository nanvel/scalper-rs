use thiserror::Error;

#[derive(Debug, Error)]
pub enum BinanceError {
    #[error("HTTP error: {0}")]
    HttpError(String),
    #[error("Auth error: {0}")]
    AuthError(String),
    #[error("API error {code}: {msg}")]
    ApiError { code: i32, msg: String },
    #[error("Parse error: {0}")]
    ParseError(String),
    #[error("Invalid parameter: {0}")]
    InvalidParameter(String),
}

impl From<reqwest::Error> for BinanceError {
    fn from(err: reqwest::Error) -> Self {
        BinanceError::HttpError(err.to_string())
    }
}

impl From<serde_json::Error> for BinanceError {
    fn from(err: serde_json::Error) -> Self {
        BinanceError::ParseError(err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, BinanceError>;
