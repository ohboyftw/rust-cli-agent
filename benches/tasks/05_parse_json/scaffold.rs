use serde::Deserialize;

// TODO: Define `DbConfig` struct with:
//   - host: String
//   - port: u16
// Derive Debug, Deserialize, PartialEq

// TODO: Define `Config` struct with:
//   - name: String
//   - version: String
//   - max_retries: u32 (default to 3 if missing from JSON)
//   - tags: Vec<String> (default to empty vec if missing)
//   - database: DbConfig
// Derive Debug, Deserialize, PartialEq

/// Parse a JSON string into a Config.
pub fn parse_config(json_str: &str) -> Result<Config, serde_json::Error> {
    serde_json::from_str(json_str)
}
