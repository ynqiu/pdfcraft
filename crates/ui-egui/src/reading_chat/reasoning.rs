//! Model-specific reasoning overrides. An absent override leaves the provider's request untouched.
use std::collections::BTreeMap;

use super::{ReadingChat, Service, compatible};

pub(super) type Preferences = BTreeMap<String, String>;

const API_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const CLAUDE_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const OPENCODE_VARIANTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

pub(super) fn valid_level(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.len() <= 64 && s.bytes().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-' | b'.'))
}

impl ReadingChat {
    fn effort_key(&self) -> Option<String> {
        // Endpoints are validated URLs with no literal whitespace. The first space separates
        // the namespace from the full model ID, including any spaces in a custom model name.
        let (provider, model) = match self.service {
            Service::Local => ("ollama", self.models.selected.trim()),
            Service::Codex => ("codex", self.harnesses.codex.model.trim()),
            Service::ClaudeCode => ("claude", self.harnesses.claude.model.trim()),
            Service::OpenCode => ("opencode", self.harnesses.opencode.effective_model()),
            Service::Compatible => {
                let endpoint = compatible::endpoint(&self.remote.url).ok()?;
                return (!self.remote.model().is_empty()).then(|| format!("{} {}", endpoint.as_str(), self.remote.model()));
            }
        };
        (!model.is_empty() || self.service == Service::ClaudeCode).then(|| format!("{provider} {model}"))
    }

    /// Capture the level along with the model at Send, before a different choice can arrive.
    pub(super) fn selected_effort(&self) -> Option<&str> {
        let selected = self.efforts.get(&self.effort_key()?)?.as_str();
        if self.service != Service::Local && !valid_level(selected) {
            return None;
        }
        let advertised = match self.service {
            Service::Codex => {
                self.harnesses.codex.known_codex_models().iter().find(|m| m.id == self.harnesses.codex.model.trim()).map(|m| &m.efforts)
            }
            Service::Compatible => self.remote_models.efforts.get(self.remote.model()),
            _ => None,
        };
        advertised.is_none_or(|levels| levels.iter().any(|level| level == selected)).then_some(selected)
    }

    pub(super) fn effort_control(&mut self, ui: &mut egui::Ui) {
        self.effort_ui(ui, false);
    }

    pub(super) fn effort_menu(&mut self, ui: &mut egui::Ui) {
        self.effort_ui(ui, true);
    }

    fn effort_ui(&mut self, ui: &mut egui::Ui, in_menu: bool) {
        let Some(key) = self.effort_key() else { return };
        let choice = self.selected_effort().unwrap_or_default().to_owned();
        let interactive = !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx());
        let mut hint = None;
        let mut suggested = None;
        let levels: Vec<&str> = match self.service {
            Service::Codex => {
                let client = &mut self.harnesses.codex;
                if interactive {
                    client.codex_models(ui.ctx(), false);
                }
                let Some(model) = client.known_codex_models().iter().find(|m| m.id == client.model.trim()) else { return };
                suggested = model.default_effort.as_deref();
                model.efforts.iter().map(String::as_str).collect()
            }
            Service::Compatible => match self.remote_models.efforts.get(self.remote.model()) {
                Some(available) => available.iter().map(String::as_str).collect(),
                None => {
                    hint = Some(tl!("Available effort levels depend on this API service and model."));
                    API_LEVELS.to_vec()
                }
            },
            Service::ClaudeCode => {
                hint = Some(tl!("Available effort levels depend on the selected model."));
                CLAUDE_LEVELS.to_vec()
            }
            Service::OpenCode => {
                hint = Some(tl!("Available variants depend on the OpenCode provider and model."));
                OPENCODE_VARIANTS.to_vec()
            }
            Service::Local => {
                let levels = if interactive {
                    self.models.thinking.levels(ui.ctx(), &self.models.selected)
                } else {
                    self.models.thinking.cached_levels(&self.models.selected)
                };
                levels.iter().map(String::as_str).collect()
            }
        };
        if levels.is_empty() {
            return;
        }
        let default = tl!("Default");
        let current = if choice.is_empty() { default } else { &choice };
        let label = tl!("Reasoning effort");
        let mut change = None;
        let mut options = |ui: &mut egui::Ui| {
            if ui.selectable_label(choice.is_empty(), default).clicked() {
                change = Some(String::new());
            }
            if let Some(level) = suggested {
                ui.weak(crate::i18n::fmt(tl!("Model recommendation: {level}"), &[("level", level)]));
            }
            for &level in &levels {
                if ui.selectable_label(choice == level, level).clicked() {
                    change = Some(level.to_owned());
                }
            }
            if let Some(hint) = hint {
                ui.add(egui::Label::new(hint).wrap());
            }
            if change.is_some() && !in_menu {
                ui.close();
            }
        };
        let text = format!("{label} · {current}");
        // egui menus share an active popup. Keep the effort options inside the model menu
        // so opening them doesn't replace the menu that owns the controls.
        let response = if in_menu {
            egui::CollapsingHeader::new(text).id_salt("reading-effort-options").show(ui, &mut options).header_response
        } else {
            super::picker_rows::settings_dropdown(ui, label, text, options)
        }
        .accessible_name(label);
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_value(current));
        if let Some(effort) = change {
            if effort.is_empty() {
                self.efforts.remove(&key);
            } else {
                self.efforts.insert(key, effort);
            }
            if !self.settings_open {
                self.finish_model_settings(ui.ctx());
            }
        }
    }
}
