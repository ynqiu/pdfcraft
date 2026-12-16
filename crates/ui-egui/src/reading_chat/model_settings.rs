//! The non-secret model choices shared by windows using one desktop profile.
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Service, compatible};

const FILE: &str = "reading-model.json";
const MAX_BYTES: u64 = 64 * 1024;
pub(super) const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ModelSettings {
    pub(super) service: Service,
    pub(super) base_url: String,
    pub(super) remote_model: String,
    pub(super) local_model: String,
    pub(super) codex_model: String,
    pub(super) efforts: super::reasoning::Preferences,
    pub(super) claude_model: String,
    pub(super) opencode_model: String,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            service: Service::Local,
            base_url: DEFAULT_BASE_URL.into(),
            remote_model: String::new(),
            local_model: String::new(),
            codex_model: String::new(),
            efforts: Default::default(),
            claude_model: String::new(),
            opencode_model: String::new(),
        }
    }
}

impl ModelSettings {
    pub(super) fn read_in(dir: &Path) -> io::Result<Self> {
        let file = match fs::File::open(dir.join(FILE)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Model settings exceed the size limit"));
        }
        let settings: Self = serde_json::from_slice(&bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid model settings"))?;
        settings.normalized()
    }

    fn normalized(&self) -> io::Result<Self> {
        let endpoint = compatible::endpoint(&self.base_url).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        // Keep the usual provider base in the editor. A literal /chat/completions at the
        // domain root (or under a repeated slash) must retain its exact routing.
        let url = endpoint.as_str();
        let base_url = url.strip_suffix("/chat/completions").filter(|base| compatible::endpoint(base).is_ok_and(|u| u == endpoint)).unwrap_or(url);
        Ok(Self {
            service: self.service,
            base_url: base_url.to_owned(),
            remote_model: self.remote_model.trim().to_owned(),
            local_model: self.local_model.trim().to_owned(),
            codex_model: self.codex_model.trim().to_owned(),
            efforts: self.efforts.clone(),
            claude_model: self.claude_model.trim().to_owned(),
            opencode_model: self.opencode_model.trim().to_owned(),
        })
    }

    /// Commit only choices edited in this window. A remote model belongs to its base URL.
    pub(super) fn save_in(&self, dir: &Path, previous: &Self) -> io::Result<()> {
        let next = self.normalized()?;
        let previous = previous.normalized()?;
        if next == previous {
            return Ok(());
        }
        let mut dirs = fs::DirBuilder::new();
        dirs.recursive(true);
        let mut lock = fs::OpenOptions::new();
        lock.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            dirs.mode(0o700);
            lock.mode(0o600);
        }
        dirs.create(dir)?;
        let lease = lock.open(dir.join("reading-model.lock"))?;
        lease.lock()?;
        let mut merged = Self::read_in(dir)?;
        if next.service != previous.service {
            merged.service = next.service;
        }
        if next.local_model != previous.local_model {
            merged.local_model = next.local_model;
        }
        if next.codex_model != previous.codex_model {
            merged.codex_model = next.codex_model;
        }
        for (key, value) in &next.efforts {
            if previous.efforts.get(key) != Some(value) {
                merged.efforts.insert(key.clone(), value.clone());
            }
        }
        for key in previous.efforts.keys() {
            if !next.efforts.contains_key(key) {
                merged.efforts.remove(key);
            }
        }
        if next.claude_model != previous.claude_model {
            merged.claude_model = next.claude_model;
        }
        if next.opencode_model != previous.opencode_model {
            merged.opencode_model = next.opencode_model;
        }
        if next.base_url != previous.base_url || next.remote_model != previous.remote_model {
            merged.base_url = next.base_url;
            merged.remote_model = next.remote_model;
        }
        let bytes = serde_json::to_vec_pretty(&merged)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Model settings exceed the size limit"));
        }
        craft::atomic::WriteOptions::default()
            .with_new_file_permissions(craft::atomic::NewFilePermissions::Private)
            .atomic_write(&dir.join(FILE), &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_profiles_merge_efforts_from_open_windows_and_clear_one_model_independently() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        fs::write(dir.join(FILE), br#"{"codex_model":"first"}"#).unwrap();
        let original = ModelSettings::read_in(dir).unwrap();
        assert!(original.efforts.is_empty());
        assert_eq!(original.codex_model, "first");

        let mut first_window = original.clone();
        first_window.efforts.insert("codex first".into(), "high".into());
        first_window.save_in(dir, &original).unwrap();
        let mut second_window = original.clone();
        second_window.efforts.insert("codex second".into(), "low".into());
        second_window.save_in(dir, &original).unwrap();

        let reopened = ModelSettings::read_in(dir).unwrap();
        assert_eq!(reopened.efforts.get("codex first").unwrap(), "high");
        assert_eq!(reopened.efforts.get("codex second").unwrap(), "low");
        let mut reset_first = first_window.clone();
        reset_first.efforts.remove("codex first");
        reset_first.save_in(dir, &first_window).unwrap();
        let reopened = ModelSettings::read_in(dir).unwrap();
        assert!(!reopened.efforts.contains_key("codex first"));
        assert_eq!(reopened.efforts.get("codex second").unwrap(), "low");
    }

    #[test]
    fn independent_windows_preserve_each_others_choices_after_reopening() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        let initial = ModelSettings::read_in(dir).unwrap();
        let remote = ModelSettings {
            service: Service::Compatible,
            base_url: "https://PROVIDER.test:443/team/v1/chat/completions/".into(),
            remote_model: "remote-model".into(),
            ..initial.clone()
        };
        remote.save_in(dir, &initial).unwrap();
        let local = ModelSettings { local_model: "local-model".into(), ..initial.clone() };
        local.save_in(dir, &initial).unwrap();
        let reopened = ModelSettings::read_in(dir).unwrap();
        assert_eq!(reopened.service, Service::Compatible);
        assert_eq!(reopened.base_url, "https://provider.test/team/v1");
        assert_eq!(reopened.remote_model, remote.remote_model);
        assert_eq!(reopened.local_model, local.local_model);
        let codex = ModelSettings { service: Service::Codex, codex_model: "codex-fixture".into(), ..initial.clone() };
        codex.save_in(dir, &initial).unwrap();
        let reopened = ModelSettings::read_in(dir).unwrap();
        assert_eq!(reopened.service, Service::Codex);
        assert_eq!(reopened.codex_model, codex.codex_model);
        assert_eq!(reopened.remote_model, remote.remote_model);
        assert_eq!(reopened.local_model, local.local_model);
        let claude = ModelSettings { service: Service::ClaudeCode, claude_model: "sonnet".into(), ..initial.clone() };
        claude.save_in(dir, &initial).unwrap();
        let opencode = ModelSettings { service: Service::OpenCode, opencode_model: "fixture/vision".into(), ..initial.clone() };
        opencode.save_in(dir, &initial).unwrap();
        let reopened = ModelSettings::read_in(dir).unwrap();
        assert_eq!(reopened.service, Service::OpenCode);
        assert_eq!(reopened.opencode_model, opencode.opencode_model);
        assert_eq!(reopened.claude_model, claude.claude_model);
        assert_eq!(reopened.codex_model, codex.codex_model);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(dir.join(FILE)).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn credential_bearing_urls_cannot_replace_a_saved_connection() {
        let profile = tempfile::tempdir().unwrap();
        let dir = profile.path();
        let initial = ModelSettings::default();
        let saved = ModelSettings { service: Service::Compatible, remote_model: "model".into(), ..initial.clone() };
        saved.save_in(dir, &initial).unwrap();
        for url in ["https://sample@provider.test/v1", "https://provider.test/v1?auth=sample", "https://provider.test/v1#sample"] {
            let invalid = ModelSettings { base_url: url.into(), ..saved.clone() };
            assert!(invalid.save_in(dir, &saved).is_err());
        }
        assert_eq!(ModelSettings::read_in(dir).unwrap(), saved);
    }
}
