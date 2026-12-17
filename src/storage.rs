//! Persistence through the SDK `ConfigStore`.

use sunrise_plugin_sdk::config::ConfigStore;
use sunrise_plugin_sdk::error::{SdkError, SdkResult};

use crate::model::PermsState;

pub const STATE_PATH: &str = "state.json";

pub fn load_state(config: &dyn ConfigStore) -> SdkResult<PermsState> {
    let Some(raw) = config.load_raw(STATE_PATH)? else {
        return Ok(PermsState::default());
    };
    let mut state: PermsState = serde_json::from_str(&raw)
        .map_err(|err| SdkError::ConfigError(format!("failed to parse {STATE_PATH}: {err}")))?;
    state.ensure_default_group();
    Ok(state)
}

pub fn save_state(config: &dyn ConfigStore, state: &PermsState) -> SdkResult<()> {
    let raw = serde_json::to_string_pretty(state)
        .map_err(|err| SdkError::ConfigError(format!("failed to serialize state: {err}")))?;
    config.save_raw(STATE_PATH, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_plugin_sdk::config::MemoryConfigStore;

    #[test]
    fn load_missing_returns_default_state() {
        let config = MemoryConfigStore::new();
        let state = load_state(&config).unwrap_or_default();
        assert!(state.groups.contains_key("default"));
    }

    #[test]
    fn roundtrip_through_config_store() {
        let config = MemoryConfigStore::new();
        let mut state = PermsState::default();
        let mut group = crate::model::Group::new("admin", 100);
        group
            .permissions
            .push(crate::model::PermNode::new("test.node", true, None));
        state.groups.insert("admin".to_owned(), group);
        assert!(save_state(&config, &state).is_ok());
        let loaded = match load_state(&config) {
            Ok(state) => state,
            Err(err) => panic!("load failed: {err}"),
        };
        assert_eq!(loaded, state);
    }
}
