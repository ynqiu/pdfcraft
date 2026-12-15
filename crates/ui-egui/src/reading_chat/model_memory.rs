//! Remember desktop choices across upgrades. Reading the Keychain can ask for macOS approval.
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use zeroize::Zeroizing;

use super::model_settings::ModelSettings;
use super::{ReadingChat, Reply, Service, background, compatible, model_keychain, poll};

type KeyLookup = Receiver<Reply<Option<Zeroizing<String>>>>;

#[derive(Default)]
pub(super) struct ModelMemory {
    profile: Option<PathBuf>,
    previous: ModelSettings,
    pending: Option<KeyLookup>,
    checked: bool,
    pub(super) error: Option<String>,
}

impl ModelMemory {
    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn cancel_lookup(&mut self) {
        self.pending = None;
        self.checked = false;
        self.error = None;
    }
}

impl ReadingChat {
    pub(crate) fn restore_model_settings(&mut self) {
        self.memory.profile = crate::settings::resolution().dir.clone();
        if self.memory.profile.is_none() {
            self.memory.error = Some(tl!("The model settings folder is unavailable.").into());
            return;
        }
        match ModelSettings::load() {
            Ok(saved) => {
                self.service = saved.service;
                self.remote.url.clone_from(&saved.base_url);
                self.remote.model.clone_from(&saved.remote_model);
                self.harnesses.codex.model.clone_from(&saved.codex_model);
                self.harnesses.claude.model.clone_from(&saved.claude_model);
                self.harnesses.opencode.model.clone_from(&saved.opencode_model);
                self.models.selected.clone_from(&saved.local_model);
                self.models.user_selected = !saved.local_model.is_empty();
                self.memory.previous = saved;
            }
            Err(_) => self.memory.error = Some(tl!("Could not load the saved model settings.").into()),
        }
    }

    pub(super) fn restore_model_key(&mut self, ctx: &egui::Context) {
        self.update_model_key(ctx, self.service == Service::Compatible);
    }

    pub(super) fn update_model_key(&mut self, ctx: &egui::Context, request: bool) {
        if let Some(result) = self.memory.pending.as_ref().and_then(poll) {
            self.memory.pending = None;
            match result {
                Ok(Some(key)) => self.remote.replace_key(key),
                Ok(None) => {}
                Err(error) => self.memory.error = Some(error),
            }
        }
        if !request || self.remote.key_edited || self.memory.checked {
            return;
        }
        let Some(profile) = self.memory.profile.clone() else { return };
        // A half-typed URL must not start a Keychain request. A completed edit is committed on Done.
        if self.remote.url != self.memory.previous.base_url {
            return;
        }
        self.memory.checked = true;
        let url = self.remote.url.clone();
        match background(ctx, move || model_keychain::load(&profile, &url)) {
            Ok(rx) => self.memory.pending = Some(rx),
            Err(error) => self.memory.error = Some(error),
        }
    }

    pub(super) fn finish_model_settings(&mut self) {
        match self.save_model_settings() {
            Ok(()) => {
                self.settings_open = false;
                self.focus_requested = true;
            }
            Err(error) => {
                self.settings_open = true;
                self.focus_requested = false;
                self.memory.error = Some(error);
            }
        }
    }

    fn save_model_settings(&mut self) -> Reply<()> {
        let Some(profile) = self.memory.profile.as_ref() else { return Ok(()) };
        let mut next = self.memory.previous.clone();
        next.service = self.service;
        match self.service {
            Service::Codex => next.codex_model = self.harnesses.codex.model.trim().to_owned(),
            Service::ClaudeCode => next.claude_model = self.harnesses.claude.model.trim().to_owned(),
            Service::OpenCode => next.opencode_model = self.harnesses.opencode.model.trim().to_owned(),
            Service::Local | Service::Compatible => {}
        }
        if self.models.user_selected && !self.models.selected.is_empty() {
            next.local_model.clone_from(&self.models.selected);
        }
        if self.service == Service::Compatible {
            compatible::endpoint(&self.remote.url)?;
            next.base_url.clone_from(&self.remote.url);
            next.remote_model = self.remote.model().to_owned();
        }
        let error = || tl!("Could not save the model settings.").to_string();
        if self.service == Service::Compatible && self.remote.key_edited && cfg!(target_os = "macos") {
            if self.remote.key.trim().is_empty() {
                model_keychain::remove(profile, &next.base_url)?;
            } else {
                std::fs::create_dir_all(profile).map_err(|_| error())?;
                model_keychain::store(profile, &next.base_url, &self.remote.key)?;
            }
            self.remote.key_edited = false;
            self.memory.checked = true;
        }
        next.save_changes(&self.memory.previous).map_err(|_| error())?;
        self.memory.previous = next;
        self.memory.error = None;
        Ok(())
    }
}
