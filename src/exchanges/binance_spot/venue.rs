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

#[cfg(test)]
mod tests {
    use super::SpotVenue;

    #[test]
    fn venue_urls() {
        assert_eq!(SpotVenue::Global.name(), "Binance Spot");
        assert_eq!(SpotVenue::Us.name(), "Binance.US Spot");
        assert_eq!(SpotVenue::Global.rest_url(), "https://api.binance.com");
        assert_eq!(SpotVenue::Us.rest_url(), "https://api.binance.us");
        assert_eq!(SpotVenue::Global.ws_url(), "wss://stream.binance.com:9443");
        assert_eq!(SpotVenue::Us.ws_url(), "wss://stream.binance.us:9443");
    }
}
