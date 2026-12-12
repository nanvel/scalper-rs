/// Binance Spot and Binance.US Spot share one API; only the hosts differ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpotVenue {
    Global,
    Us,
}

impl SpotVenue {
    pub fn name(&self) -> &'static str {
        match self {
            SpotVenue::Global => "Binance Spot",
            SpotVenue::Us => "Binance.US Spot",
        }
    }

    pub fn rest_url(&self) -> &'static str {
        match self {
            SpotVenue::Global => "https://api.binance.com",
            SpotVenue::Us => "https://api.binance.us",
        }
    }

    pub fn ws_url(&self) -> &'static str {
        match self {
            SpotVenue::Global => "wss://stream.binance.com:9443",
            SpotVenue::Us => "wss://stream.binance.us:9443",
        }
    }
}
