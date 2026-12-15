//! Use OpenCode's own global model or last choice without loading its plugins or credential file.
use std::collections::HashSet;
use std::env;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde_json::Value;

const MAX_BYTES: usize = 512 * 1024;

pub(super) fn discover() -> Option<String> {
    let home = env::home_dir()?;
    let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("opencode");
    let state = env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/state")).join("opencode/model.json");
    let mut paths: Vec<_> = ["config.json", "opencode.json", "opencode.jsonc"].map(|name| config.join(name)).into();
    if let Some(path) = env::var_os("OPENCODE_CONFIG") {
        paths.push(PathBuf::from(path));
    }
    if let Some(dir) = env::var_os("OPENCODE_CONFIG_DIR") {
        let dir = PathBuf::from(dir);
        paths.extend(["opencode.json", "opencode.jsonc"].map(|name| dir.join(name)));
    }
    preferred(&paths, &state)
}

fn read(path: &Path) -> io::Result<String> {
    if !path.is_absolute() || !path.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut text = String::new();
    File::open(path)?.take(MAX_BYTES as u64 + 1).read_to_string(&mut text)?;
    if text.len() > MAX_BYTES { Err(io::ErrorKind::InvalidData.into()) } else { Ok(text) }
}

fn preferred(paths: &[PathBuf], state: &Path) -> Option<String> {
    let mut configured = None;
    let mut custom = HashSet::new();
    let mut disabled = HashSet::new();
    let mut enabled = None;
    for path in paths {
        let text = match read(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        let cfg = craft_jsonc::parse_bounded(&text, false, MAX_BYTES).ok()?.to_value();
        if let Some(model) = cfg["model"].as_str() {
            configured = Some(model.to_owned());
        }
        // A named provider may override a built-in endpoint. Never silently contact
        // the built-in service when the user's chosen model uses a custom route.
        if let Some(providers) = cfg["provider"].as_object() {
            custom.extend(providers.keys().cloned());
        }
        if let Some(list) = cfg["disabled_providers"].as_array() {
            disabled.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        if let Some(list) = cfg["enabled_providers"].as_array() {
            enabled = Some(list.iter().filter_map(Value::as_str).map(str::to_owned).collect::<HashSet<_>>());
        }
    }
    let model = configured.or_else(|| {
        let recent: Value = serde_json::from_str(&read(state).ok()?).ok()?;
        recent["recent"].as_array()?.iter().find_map(|item| Some(format!("{}/{}", item["providerID"].as_str()?, item["modelID"].as_str()?)))
    })?;
    let (provider, name) = model.split_once('/')?;
    if provider.is_empty() || name.is_empty() || model.len() > 512 || !model.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c)) {
        return None;
    }
    if custom.contains(provider) || disabled.contains(provider) || enabled.is_some_and(|list| !list.contains(provider)) {
        return None;
    }
    Some(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn explicit_global_choice_precedes_recent_and_custom_endpoints_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let config = [dir.path().join("opencode.jsonc")];
        let state = dir.path().join("model.json");
        fs::write(&state, r#"{"recent":[{"providerID":"public","modelID":"last/model"}]}"#).unwrap();
        assert_eq!(preferred(&config, &state).as_deref(), Some("public/last/model"));
        fs::write(&config[0], "{ // preferred model\n \"model\": \"first/choice\", }").unwrap();
        assert_eq!(preferred(&config, &state).as_deref(), Some("first/choice"));
        fs::write(&config[0], r#"{"model":"first/choice","provider":{"first":{"options":{"baseURL":"https://private.example"}}}}"#).unwrap();
        assert!(preferred(&config, &state).is_none());
    }
}
