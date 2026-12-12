use crate::exchanges::base::http_client;
use crate::models::{Candle, Symbol, Timestamp};
use reqwest::{Client, Response};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::str::FromStr;
use tokio::runtime::Runtime;

const BASE_URL: &str = "https://api.gateio.ws/api/v4";

pub struct GateioClient {
    client: Client,
    settle: String,
    contract: String,
    runtime: Runtime,
}

#[derive(Debug)]
pub enum GateioError {
    ReqwestError(reqwest::Error),
    ParseError(String),
    ApiError { label: String, message: String },
}

impl From<reqwest::Error> for GateioError {
    fn from(err: reqwest::Error) -> Self {
        GateioError::ReqwestError(err)
    }
}

impl std::fmt::Display for GateioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GateioError::ReqwestError(e) => write!(f, "Request error: {}", e),
            GateioError::ParseError(e) => write!(f, "Parse error: {}", e),
            GateioError::ApiError { label, message } => {
                write!(f, "API error {}: {}", label, message)
            }
        }
    }
}

impl std::error::Error for GateioError {}

type Result<T> = std::result::Result<T, GateioError>;

impl GateioClient {
    pub fn new(contract: String) -> Self {
        Self {
            client: http_client(),
            settle: "usdt".to_string(),
            contract,
            runtime: Runtime::new().expect("Failed to create GateioClient Tokio runtime"),
        }
    }

    async fn handle_response<T: DeserializeOwned>(&self, response: Response) -> Result<T> {
        let status = response.status();
        let text = response.text().await?;

        if status.is_success() {
            serde_json::from_str(&text).map_err(|e| {
                GateioError::ParseError(format!("Failed to parse response: {}. Body: {}", e, text))
            })
        } else {
            if let Ok(api_error) = serde_json::from_str::<ApiError>(&text) {
                Err(GateioError::ApiError {
                    label: api_error.label,
                    message: api_error.message,
                })
            } else {
                Err(GateioError::ApiError {
                    label: status.as_u16().to_string(),
                    message: text,
                })
            }
        }
    }

    async fn get_public<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: Option<&[(&str, &str)]>,
    ) -> Result<T> {
        let mut url = format!("{}{}", BASE_URL, endpoint);

        if let Some(params) = params {
            let query = params
                .iter()
                .map(|(k, v)| format!("{}={}", k, v))
                .collect::<Vec<_>>()
                .join("&");
            url.push_str(&format!("?{}", query));
        }

        let response = self
            .client
            .get(&url)
            .header("Gate-Size-Decimal", "1")
            .send()
            .await?;
        self.handle_response(response).await
    }

    // === Public API endpoints ===

    pub async fn get_symbol(&self) -> Result<Symbol> {
        let endpoint = format!("/futures/{}/contracts/{}", self.settle, self.contract);
        let contract_info: ContractInfo = self.get_public(&endpoint, None).await?;

        let tick_size =
            Decimal::from_str(&contract_info.order_price_round).unwrap_or(Decimal::new(1, 1));
        let step_size = Decimal::from_str(&contract_info.quanto_multiplier).unwrap_or(Decimal::ONE);
        let min_notional = Decimal::from(contract_info.order_size_min);

        Ok(Symbol {
            slug: self.contract.clone(),
            tick_size,
            step_size,
            min_notional,
        })
    }

    pub fn get_symbol_sync(&self) -> Result<Symbol> {
        self.runtime.block_on(self.get_symbol())
    }

    pub async fn get_candles(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        let endpoint = format!("/futures/{}/candlesticks", self.settle);
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("contract", self.contract.as_str()),
            ("interval", interval),
            ("limit", limit_str.as_str()),
        ];

        let data: Vec<CandleData> = self.get_public(&endpoint, Some(&params)).await?;

        let candles: Vec<Candle> = data
            .iter()
            .map(|k| Candle {
                open_time: Timestamp::from_seconds(k.t),
                open: Decimal::from_str(&k.o).unwrap_or_default(),
                high: Decimal::from_str(&k.h).unwrap_or_default(),
                low: Decimal::from_str(&k.l).unwrap_or_default(),
                close: Decimal::from_str(&k.c).unwrap_or_default(),
                volume: Decimal::from(k.v),
            })
            .collect();

        Ok(candles)
    }

    pub fn get_candles_sync(&self, interval: &str, limit: usize) -> Result<Vec<Candle>> {
        self.runtime.block_on(self.get_candles(interval, limit))
    }

    pub async fn get_depth(&self, limit: usize) -> Result<DepthSnapshot> {
        let endpoint = format!("/futures/{}/order_book", self.settle);
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("contract", self.contract.as_str()),
            ("limit", limit_str.as_str()),
            ("interval", "0"),
            ("with_id", "true"),
        ];

        let result: DepthSnapshot = self.get_public(&endpoint, Some(&params)).await?;

        Ok(result)
    }

    pub async fn get_contract_stats(&self, limit: usize) -> Result<Vec<ContractStats>> {
        let endpoint = format!("/futures/{}/contract_stats", self.settle);
        let limit_str = limit.to_string();
        let params: Vec<(&str, &str)> = vec![
            ("contract", self.contract.as_str()),
            ("interval", "1m"),
            ("limit", limit_str.as_str()),
        ];

        self.get_public(&endpoint, Some(&params)).await
    }

    pub fn get_contract_stats_sync(&self, limit: usize) -> Result<Vec<ContractStats>> {
        self.runtime.block_on(self.get_contract_stats(limit))
    }

    // === Private API endpoints (require authentication) ===
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiError {
    pub label: String,
    pub message: String,
}

#[derive(Deserialize, Debug)]
pub struct ContractInfo {
    order_price_round: String,
    quanto_multiplier: String,
    order_size_min: i64,
}

#[derive(Deserialize)]
struct CandleData {
    t: u64,
    #[serde(rename = "o")]
    o: String,
    #[serde(rename = "h")]
    h: String,
    #[serde(rename = "l")]
    l: String,
    #[serde(rename = "c")]
    c: String,
    #[serde(rename = "v")]
    v: i64,
}

#[derive(Deserialize, Debug)]
pub struct DepthSnapshot {
    pub id: u64,
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
}

#[derive(Deserialize, Debug)]
pub struct DepthLevel {
    pub p: String, // price
    pub s: i64,    // size
}

#[derive(Deserialize, Debug)]
pub struct ContractStats {
    pub time: u64,
    #[serde(rename = "open_interest")]
    pub open_interest: u64,
}
