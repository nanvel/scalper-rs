use super::client::GateioClient;
use crate::models::{Log, LogLevel, SharedOpenInterestState, Timestamp};
use std::sync::mpsc::Sender;
use rust_decimal::Decimal;
use tokio::time::{Duration, sleep};

pub async fn start_open_interest_stream(
    client: &GateioClient,
    _contract: &String,
    _settle: &String,
    shared_open_interest_state: SharedOpenInterestState,
    logs: &Sender<Log>,
) -> Result<(), Box<dyn std::error::Error>> {
    let get_oi = async |limit| match client.get_contract_stats(limit).await {
        Ok(contract_stats_list) => {
            let mut buffer = shared_open_interest_state.write().unwrap();
            let mut last_time = 0;

            for contract_stats in &contract_stats_list {
                last_time = contract_stats.time;
                let value = Decimal::from(contract_stats.open_interest);
                let timestamp = Timestamp::from_seconds(contract_stats.time);

                buffer.push(&timestamp, value);
            }

            if last_time > 0 {
                buffer.updated = Timestamp::from_seconds(last_time);
                buffer.online = true;
            }
        }
        Err(e) => {
            logs.send(Log::new(
                LogLevel::Warning("OI".to_string(), Some(5)),
                format!("Failed to fetch open interest: {}", e),
                None,
            ))
            .ok();
            let mut buffer = shared_open_interest_state.write().unwrap();
            buffer.online = false;
        }
    };

    get_oi(1000).await;

    loop {
        sleep(Duration::from_secs(20)).await;

        get_oi(5).await;
    }
}
