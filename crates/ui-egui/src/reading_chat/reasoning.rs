//! Model-specific reasoning overrides. An absent override leaves the provider's request untouched.
use std::collections::BTreeMap;

use super::{ReadingChat, Service, compatible, picker_rows};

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
            Service::Codex => self.harnesses.codex.known_models().iter().find(|m| m.id == self.harnesses.codex.model.trim()).map(|m| &m.efforts),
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
                    client.models(ui.ctx(), false);
                }
                let Some(model) = client.known_models().iter().find(|m| m.id == client.model.trim()) else { return };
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
            // The composer also has a model catalog above this list. Keep both reachable in short windows.
            let height = ui.ctx().content_rect().height() * if in_menu { 0.25 } else { 0.5 };
            egui::ScrollArea::vertical().id_salt(("effort-levels", &key)).min_scrolled_height(height).max_height(height).show(ui, |ui| {
                if picker_rows::model(ui, default, choice.is_empty()).clicked() {
                    change = Some(String::new());
                }
                if let Some(level) = suggested {
                    ui.weak(crate::i18n::fmt(tl!("Model recommendation: {level}"), &[("level", level)]));
                }
                for &level in &levels {
                    if picker_rows::model(ui, level, choice == level).clicked() {
                        change = Some(level.to_owned());
                    }
                }
            });
            if let Some(hint) = hint {
                ui.add(egui::Label::new(hint).wrap());
            }
            if change.is_some() && !in_menu {
                ui.close();
            }
        };
        // egui menus share an active popup. Keep the effort options inside the model menu
        // so opening them doesn't replace the menu that owns the controls.
        let response = if in_menu {
            egui::CollapsingHeader::new(format!("{label} · {current}"))
                .id_salt("reading-effort-options")
                .show_unindented(ui, &mut options)
                .header_response
        } else {
            super::settings_form::section_gap(ui);
            picker_rows::settings_dropdown(ui, label, current.to_owned(), options)
        }
        .accessible_name(label);
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_value(current));
        if let Some(effort) = change {
            if !in_menu {
                response.request_focus();
            }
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

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use craft::ui::testing::Fixture;

    #[test]
    fn keyboard_navigation_scrolls_a_hidden_effort_into_view_before_selection() {
        let mut chat = ReadingChat { service: Service::Compatible, settings_open: true, ..Default::default() };
        chat.remote.model = "example".into();
        let reading = Rc::new(RefCell::new(chat));
        let panel = reading.clone();
        let mut fixture = Fixture::new(move |ui| panel.borrow_mut().effort_menu(ui));
        fixture.settle();
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
        fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
        let last_is_visible = |fixture: &mut Fixture| {
            fixture.frame_clipped_shapes().iter().any(|(clip, shape)| {
                matches!(shape, egui::Shape::Text(text) if text.galley.text() == "max" && clip.contains_rect(text.galley.rect.translate(text.pos.to_vec2())))
            })
        };
        assert!(!last_is_visible(&mut fixture));
        for _ in 0..=API_LEVELS.len() {
            fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
        }
        fixture.idle(30);
        assert_eq!(fixture.tree().focused_key(), fixture.by_label("max").unwrap().node);
        assert!(last_is_visible(&mut fixture));
        fixture.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(reading.borrow().selected_effort(), Some("max"));
    }
}
