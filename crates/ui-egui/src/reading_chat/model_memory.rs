//! Remember desktop choices across upgrades. Reading the Keychain can ask for macOS approval.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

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
    writer: Option<SettingsWriter>,
    save_reply: Option<Receiver<Reply<SavedChoice>>>,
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
        let Some(profile) = &self.memory.profile else {
            self.memory.error = Some(tl!("The model settings folder is unavailable.").into());
            return;
        };
        match ModelSettings::read_in(profile) {
            Ok(saved) => {
                self.service = saved.service;
                self.efforts.clone_from(&saved.efforts);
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

    pub(super) fn finish_model_settings(&mut self, ctx: &egui::Context) {
        if self.save_model_settings(ctx) {
            self.settings_open = false;
            self.focus_requested = true;
        }
    }

    pub(super) fn save_model_settings(&mut self, ctx: &egui::Context) -> bool {
        // A late completion cannot change the editor or report a superseded choice's error.
        self.memory.save_reply = None;
        match self.queue_model_settings(ctx) {
            Ok(()) => {
                if self.memory.profile.is_some() {
                    self.memory.error = None;
                }
                true
            }
            Err(error) => {
                self.model_save_failed(error);
                false
            }
        }
    }

    fn queue_model_settings(&mut self, ctx: &egui::Context) -> Reply<()> {
        if self.memory.writer.as_ref().is_some_and(|writer| writer.thread.is_finished()) {
            self.memory.finish_writes();
        }
        let Some(profile) = &self.memory.profile else { return Ok(()) };
        let choice = ModelChoice::from_chat(self)?;
        let writer = match &mut self.memory.writer {
            Some(writer) => writer,
            slot => slot.insert(SettingsWriter::start(profile.clone(), self.memory.previous.clone(), ctx.clone())?),
        };
        let (tx, rx) = mpsc::channel();
        if writer.requests.send((choice, tx)).is_err() {
            self.memory.finish_writes();
            return Err(save_error());
        }
        self.memory.save_reply = Some(rx);
        Ok(())
    }

    pub(super) fn poll_model_settings(&mut self) {
        let Some(result) = self.memory.save_reply.as_ref().and_then(poll) else { return };
        self.memory.save_reply = None;
        match result {
            Ok(saved) => {
                self.memory.previous = saved.settings;
                if saved.stored_key_epoch == Some(self.connection_epoch) {
                    self.remote.key_edited = false;
                    self.memory.checked = true;
                }
            }
            Err(error) => self.model_save_failed(error),
        }
    }

    fn model_save_failed(&mut self, error: String) {
        self.settings_open = true;
        self.focus_requested = false;
        self.memory.error = Some(error);
    }

    pub(crate) fn finish_model_writes(&mut self) {
        self.memory.finish_writes();
        self.poll_model_settings();
    }
}

fn save_error() -> String {
    tl!("Could not save the model settings.").to_owned()
}

/// Capture only the fields the reader committed. The worker merges them into its last
/// successful choice in submission order, including when a previous write failed.
struct ModelChoice {
    efforts: super::reasoning::Preferences,
    service: Service,
    model: String,
    local_model: Option<String>,
    base_url: String,
    edited_key: Option<(u64, Zeroizing<String>)>,
}

impl ModelChoice {
    fn from_chat(chat: &ReadingChat) -> Reply<Self> {
        let service = chat.service;
        let model = match service {
            Service::Compatible => {
                compatible::endpoint(&chat.remote.url)?;
                chat.remote.model()
            }
            Service::Local => "",
            _ => chat.harnesses.get(service).map_or("", |client| client.model.trim()),
        };
        Ok(Self {
            efforts: chat.efforts.clone(),
            service,
            model: model.to_owned(),
            local_model: (chat.models.user_selected && !chat.models.selected.is_empty()).then(|| chat.models.selected.clone()),
            base_url: chat.remote.url.clone(),
            edited_key: (service == Service::Compatible && chat.remote.key_edited && cfg!(target_os = "macos"))
                .then(|| (chat.connection_epoch, chat.remote.key.clone())),
        })
    }

    fn write(self, profile: &Path, saved: &mut SavedChoice) -> Reply<()> {
        let mut next = saved.settings.clone();
        next.service = self.service;
        next.efforts = self.efforts;
        if let Some(local_model) = self.local_model {
            next.local_model = local_model;
        }
        match self.service {
            Service::Compatible => {
                next.base_url = self.base_url;
                next.remote_model = self.model;
                if let Some((epoch, key)) = self.edited_key
                    && saved.stored_key_epoch != Some(epoch)
                {
                    if key.trim().is_empty() {
                        model_keychain::remove(profile, &next.base_url)?;
                    } else {
                        std::fs::create_dir_all(profile).map_err(|_| save_error())?;
                        model_keychain::store(profile, &next.base_url, &key)?;
                    }
                    saved.stored_key_epoch = Some(epoch);
                }
            }
            Service::Codex => next.codex_model = self.model,
            Service::ClaudeCode => next.claude_model = self.model,
            Service::OpenCode => next.opencode_model = self.model,
            Service::Local => {}
        }
        next.save_in(profile, &saved.settings).map_err(|_| save_error())?;
        saved.settings = next;
        Ok(())
    }
}

#[derive(Clone)]
struct SavedChoice {
    settings: ModelSettings,
    stored_key_epoch: Option<u64>,
}

type WriteRequest = (ModelChoice, Sender<Reply<SavedChoice>>);

struct SettingsWriter {
    requests: Sender<WriteRequest>,
    thread: JoinHandle<()>,
}

impl SettingsWriter {
    fn start(profile: PathBuf, initial: ModelSettings, ctx: egui::Context) -> Reply<Self> {
        let (requests, jobs) = mpsc::channel::<WriteRequest>();
        let language = crate::i18n::current();
        let thread = std::thread::Builder::new()
            .name("reading-model-settings".into())
            .spawn(move || {
                crate::i18n::set_current(language);
                let mut saved = SavedChoice { settings: initial, stored_key_epoch: None };
                for (choice, reply) in jobs {
                    let result = choice.write(&profile, &mut saved).map(|()| saved.clone());
                    let _ = reply.send(result);
                    ctx.request_repaint();
                }
            })
            .map_err(|_| save_error())?;
        Ok(Self { requests, thread })
    }
}

impl ModelMemory {
    fn finish_writes(&mut self) {
        if let Some(writer) = self.writer.take() {
            drop(writer.requests);
            let _ = writer.thread.join();
        }
    }
}

impl Drop for ModelMemory {
    fn drop(&mut self) {
        self.finish_writes();
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::time::Duration;

    use super::*;

    impl ModelMemory {
        pub(in crate::reading_chat) fn for_test_profile(dir: &Path) -> Self {
            let mut memory = Self::default();
            memory.profile = Some(dir.to_owned());
            memory
        }
    }

    #[test]
    fn rapid_model_changes_return_before_the_lease_is_released_and_flush_in_order_on_exit() {
        let dir = tempfile::tempdir().unwrap();
        let initial = ModelSettings { local_model: "local-first".into(), ..ModelSettings::default() };
        initial.save_in(dir.path(), &ModelSettings::default()).unwrap();
        let mut chat = ReadingChat::default();
        chat.memory.profile = Some(dir.path().to_owned());
        chat.memory.previous = initial.clone();

        let other_window = ModelSettings { opencode_model: "other-window".into(), ..initial.clone() };
        other_window.save_in(dir.path(), &initial).unwrap();
        let lease = OpenOptions::new().write(true).open(dir.path().join("reading-model.lock")).unwrap();
        lease.lock().unwrap();
        let (release, blocked) = mpsc::channel();
        let lock_holder = std::thread::spawn(move || {
            let submitted = blocked.recv_timeout(Duration::from_secs(5)).is_ok();
            drop(lease);
            submitted
        });

        let ctx = egui::Context::default();
        chat.models.user_selected = true;
        chat.models.selected = "local-second".into();
        chat.finish_model_settings(&ctx);
        chat.service = Service::Compatible;
        chat.remote.model = "remote-choice".into();
        chat.finish_model_settings(&ctx);
        chat.service = Service::Local;
        chat.models.selected = initial.local_model.clone();
        chat.finish_model_settings(&ctx);
        let _ = release.send(());
        assert!(lock_holder.join().unwrap(), "model changes must return while another window holds the lease");
        chat.finish_model_writes();
        let saved = ModelSettings::read_in(dir.path()).unwrap();
        assert_eq!(saved.service, Service::Local);
        assert_eq!(saved.local_model, initial.local_model);
        assert_eq!(saved.remote_model, "remote-choice");
        assert_eq!(saved.opencode_model, "other-window");
    }

    #[test]
    fn blocked_save_reports_failure_and_the_same_model_can_be_saved_after_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profile");
        fs::write(&profile, b"not a directory").unwrap();
        let mut chat = ReadingChat::default();
        chat.memory.profile = Some(profile.clone());
        chat.service = Service::Compatible;
        chat.remote.model = "chosen".into();
        let ctx = egui::Context::default();
        chat.finish_model_settings(&ctx);
        chat.finish_model_writes();
        chat.poll_model_settings();
        assert!(chat.memory.error.is_some() && chat.settings_open);
        fs::remove_file(&profile).unwrap();
        chat.finish_model_settings(&ctx);
        chat.finish_model_writes();
        chat.poll_model_settings();
        assert!(chat.memory.error.is_none() && !chat.settings_open);
        assert_eq!(ModelSettings::read_in(&profile).unwrap().remote_model, "chosen");
    }
}
