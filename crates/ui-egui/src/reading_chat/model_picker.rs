//! Switch the unsent question's destination without moving conversation history.
use std::collections::HashMap;

use egui::{Button, Popup, PopupCloseBehavior, Response, Ui};

use super::{Conversation, DocId, PastedImage, Politeness, ReadingChat, Service, announce};

#[derive(Default)]
pub(super) struct Picker {
    group: Group,
    request_catalog: bool,
    // Keep a manually configured CLI model available when trying its default this session.
    explicit_models: HashMap<Service, String>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Group {
    #[default]
    Ollama,
    Compatible,
    Harnesses,
}

impl From<Service> for Group {
    fn from(service: Service) -> Self {
        match service {
            Service::Local => Self::Ollama,
            Service::Compatible => Self::Compatible,
            _ => Self::Harnesses,
        }
    }
}

pub(super) struct Draft {
    text: String,
    images: Vec<PastedImage>,
    page_image: bool,
    page_only: bool,
}

impl Draft {
    pub(super) fn for_retry(text: String, images: Vec<PastedImage>, page_image: bool, page_only: bool) -> Self {
        Self { text, images, page_image, page_only }
    }

    fn take(chat: &mut Conversation) -> Self {
        Self {
            text: std::mem::take(&mut chat.draft),
            images: std::mem::take(&mut chat.images),
            page_image: std::mem::take(&mut chat.include_image),
            page_only: chat.page_only,
        }
    }

    fn put(self, chat: &mut Conversation) {
        chat.draft = self.text;
        chat.images = self.images;
        chat.include_image = self.page_image;
        chat.page_only = self.page_only;
    }
}

impl Conversation {
    fn has_draft(&self) -> bool {
        !self.draft.is_empty() || !self.images.is_empty() || self.include_image
    }

    pub(super) fn resume_saved_draft(&mut self) {
        if let Some(previous) = self.saved_drafts.pop() {
            previous.put(self);
        }
    }
}

pub(super) fn trigger(ui: &mut Ui, model: &str, enabled: bool) -> Response {
    let name = format!("{model} ▾");
    let width = (ui.painter().layout_no_wrap(name.clone(), egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color()).size().x
        + 2.0 * ui.spacing().button_padding.x)
        .min(155.0)
        .min(ui.available_width().max(0.0));
    let response = ui
        .add_enabled_ui(enabled, |ui| ui.add_sized([width, ui.spacing().interact_size.y], Button::new(name).frame_when_inactive(false).truncate()))
        .inner
        .accessible_name(tl!("Switch model"))
        .on_hover_text(format!("{model} · {}", tl!("Switch model")));
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_value(model));
    response
}

enum Action {
    Pick(Service, String),
    Settings(Service),
    Resume,
}

impl ReadingChat {
    pub(super) fn picker_label(&self) -> &str {
        let label = match self.service {
            Service::Local => self.models.selected.as_str(),
            Service::Compatible => self.remote.model(),
            service => self.harnesses.get(service).map_or("", |client| client.label()),
        };
        if label.is_empty() { tl!("Choose model") } else { label }
    }

    pub(super) fn model_popup(&mut self, id: DocId, trigger: &Response, panel_width: f32) {
        if !trigger.enabled() {
            return;
        }
        if trigger.clicked() {
            self.picker.group = self.service.into();
            self.picker.request_catalog = self.service == Service::Compatible;
        }
        let outer_width = panel_width.min(trigger.ctx.content_rect().width()).min(480.0);
        let popup =
            Popup::menu(trigger).align(egui::emath::RectAlign::TOP_END).width(outer_width).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let Some(action) = popup
            .show(|ui| {
                // The popup Area uses its default width only for the first layout proposal.
                // Fix the content width too, so a short tab cannot shrink the whole menu.
                let frame = egui::Frame::popup(ui.style());
                ui.set_width((outer_width - frame.total_margin().sum().x).max(1.0));
                let mut action = None;
                ui.horizontal_wrapped(|ui| {
                    for (group, label) in
                        [(Group::Ollama, "Ollama"), (Group::Compatible, tl!("OpenAI-compatible")), (Group::Harnesses, tl!("Local assistants"))]
                    {
                        if ui.selectable_value(&mut self.picker.group, group, label).clicked() {
                            self.picker.request_catalog = group == Group::Compatible;
                        }
                    }
                });
                ui.separator();
                match self.picker.group {
                    Group::Ollama => {
                        self.models.update(ui.ctx());
                        let mut selected = None;
                        egui::ScrollArea::vertical().id_salt("picker-ollama").max_height(160.0).show(ui, |ui| {
                            for name in &self.models.names {
                                if choice(ui, self.service == Service::Local && name == &self.models.selected, name) {
                                    selected = Some(name.clone());
                                }
                            }
                        });
                        action = selected.map(|name| Action::Pick(Service::Local, name));
                        if self.models.reply.is_some() {
                            ui.spinner();
                        } else {
                            if self.models.names.is_empty() {
                                ui.weak(tl!("Start Ollama on this computer and install a chat model, then refresh the list."));
                            }
                            if ui.small_button(tl!("Refresh models")).clicked() {
                                self.models.refresh(ui.ctx());
                            }
                        }
                    }
                    Group::Compatible => {
                        self.update_model_key(ui.ctx(), true);
                        let model = self.remote.model();
                        let valid = self.remote.host().is_ok();
                        if valid && !model.is_empty() && !self.remote_models.listed(model) && choice(ui, self.service == Service::Compatible, model) {
                            action = Some(Action::Pick(Service::Compatible, model.to_owned()));
                        }
                        let mut selected = if self.service == Service::Compatible { model.to_owned() } else { String::new() };
                        if self.memory.loading() {
                            ui.spinner();
                        } else {
                            let configured =
                                !model.is_empty() || !self.remote.key.is_empty() || self.remote.url != super::model_settings::DEFAULT_BASE_URL;
                            let fetch = std::mem::take(&mut self.picker.request_catalog) && configured;
                            if self.remote_models.picker(ui, &self.remote.url, &self.remote.key, fetch, &mut selected) {
                                action = Some(Action::Pick(Service::Compatible, selected));
                            }
                        }
                    }
                    Group::Harnesses => action = self.harness_choices(ui),
                }
                ui.separator();
                if self.conversations.get(&(id, self.service)).is_some_and(|chat| !chat.saved_drafts.is_empty())
                    && ui.button(tl!("Switch to saved draft")).clicked()
                {
                    action = Some(Action::Resume);
                }
                if ui.button(tl!("Model settings")).clicked() {
                    let service = match self.picker.group {
                        Group::Ollama => Service::Local,
                        Group::Compatible => Service::Compatible,
                        Group::Harnesses if self.harnesses.get(self.service).is_some() => self.service,
                        Group::Harnesses => Service::Codex,
                    };
                    action = Some(Action::Settings(service));
                }
                if action.is_some() {
                    ui.close();
                }
                action
            })
            .and_then(|response| response.inner)
        else {
            return;
        };
        if let Action::Pick(target, _) | Action::Settings(target) = &action
            && self.conversations.get(&(id, *target)).is_some_and(Conversation::preparing_image)
        {
            announce(&trigger.ctx, tl!("Preparing screenshot…"), Politeness::Polite);
            return;
        }
        match action {
            Action::Pick(service, name) => {
                self.move_draft(id, service);
                match service {
                    Service::Local => {
                        self.models.selected = name;
                        self.models.user_selected = true;
                    }
                    Service::Compatible => self.remote.model = name,
                    service => {
                        if let Some(client) = self.harnesses.get_mut(service) {
                            client.model = name;
                        }
                    }
                }
                self.finish_model_settings();
                announce(&trigger.ctx, self.picker_label().to_owned(), Politeness::Polite);
            }
            Action::Settings(service) => {
                self.move_draft(id, service);
                self.settings_open = true;
            }
            Action::Resume => {
                let chat = self.conversations.entry((id, self.service)).or_default();
                let active = chat.has_draft().then(|| Draft::take(chat));
                chat.resume_saved_draft();
                chat.saved_drafts.extend(active);
                self.focus_requested = true;
            }
        }
    }

    fn move_draft(&mut self, id: DocId, destination: Service) {
        if self.service == destination {
            return;
        }
        let source = self.conversations.entry((id, self.service)).or_default();
        let page_only = source.page_only;
        let active = source.has_draft().then(|| Draft::take(source));
        source.resume_saved_draft();
        let target = self.conversations.entry((id, destination)).or_default();
        if let Some(active) = active {
            if target.has_draft() {
                let previous = Draft::take(target);
                target.saved_drafts.push(previous);
            }
            active.put(target);
        } else if !target.has_draft() {
            target.page_only = page_only;
        }
        self.service = destination;
        self.focus_requested = true;
    }

    fn harness_choices(&mut self, ui: &mut Ui) -> Option<Action> {
        self.harnesses.discover();
        let mut found = false;
        let mut action = None;
        for service in [Service::Codex, Service::ClaudeCode, Service::OpenCode] {
            let Some(client) = self.harnesses.get(service).filter(|client| client.available()) else { continue };
            let name = client.name();
            found = true;
            let active = self.service == service;
            let model = client.model.trim();
            if !model.is_empty() && client.destination().0.is_ok() {
                self.picker.explicit_models.insert(service, model.to_owned());
            }
            let configured = self.picker.explicit_models.get(&service);
            let default = match service {
                Service::OpenCode => client.detected_model(),
                _ => Some(tl!("Default model")),
            };
            if let Some(default) = default {
                let label = format!("{name} · {default}");
                if choice(ui, active && (model.is_empty() || model == default), &label) {
                    action = Some(Action::Pick(service, String::new()));
                }
            }
            if let Some(saved) = configured.filter(|id| default != Some(id.as_str())) {
                if choice(ui, active && model == saved, &format!("{name} · {saved}")) {
                    action = Some(Action::Pick(service, saved.clone()));
                }
            } else if default.is_none() && ui.button(format!("{name} · {}", tl!("Set model…"))).clicked() {
                action = Some(Action::Settings(service));
            }
        }
        if !found {
            ui.weak(tl!("No supported local assistants found."));
        }
        if ui.small_button(tl!("Check again")).clicked() {
            self.harnesses.recheck();
        }
        action
    }
}

fn choice(ui: &mut Ui, selected: bool, label: &str) -> bool {
    let visible = if selected { format!("✓  {label}") } else { label.to_owned() };
    ui.add(Button::selectable(selected, visible).min_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y)).wrap())
        .accessible_name(label)
        .on_hover_text(label)
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_tabs_share_one_row_in_a_reader_sidebar() {
        use craft::ui::testing::Fixture;

        let mut reading = ReadingChat::default();
        reading.models.asked = true;
        reading.models.names = vec!["a-model-with-a-longer-display-name".into()];
        let mut fixture = Fixture::new(move |ui| {
            let button = trigger(ui, reading.picker_label(), true);
            reading.model_popup(DocId(1), &button, 360.0);
        });
        fixture.settle();
        let opener = fixture.by_label(tl!("Switch model")).unwrap();
        fixture.click(&opener);
        fixture.settle();
        let local = fixture.by_label("Ollama").unwrap().rect;
        let remote = fixture.by_label(tl!("OpenAI-compatible")).unwrap().rect;
        let assistants = fixture.by_label(tl!("Local assistants")).unwrap().rect;
        let model = fixture.by_label("a-model-with-a-longer-display-name").unwrap().rect;
        assert!(local.right() <= remote.left() && remote.right() <= assistants.left());
        assert!(remote.y_range().contains(local.center().y) && assistants.y_range().contains(local.center().y));
        assert!(model.width() >= assistants.right() - local.left());
    }

    #[test]
    fn current_draft_follows_the_choice_and_restores_each_earlier_draft() {
        let id = DocId(2);
        let mut reading = ReadingChat::default();
        for (service, text) in [(Service::Local, "live"), (Service::Compatible, "remote draft"), (Service::Codex, "CLI draft")] {
            reading.conversations.entry((id, service)).or_default().draft = text.into();
        }
        let origin = reading.conversations.get_mut(&(id, Service::Local)).unwrap();
        origin.include_image = true;
        origin.page_only = true;
        origin.error = Some("local conversation".into());
        let ctx = egui::Context::default();
        origin.images.push(PastedImage {
            png: std::sync::Arc::from(b"one synthetic payload".as_slice()),
            size: [1, 1],
            preview: ctx.load_texture("own test image", egui::ColorImage::filled([1, 1], egui::Color32::WHITE), Default::default()),
        });
        reading.move_draft(id, Service::Compatible);
        reading.move_draft(id, Service::Codex);
        let remote = &reading.conversations[&(id, Service::Compatible)];
        assert_eq!(remote.draft, "remote draft");
        assert!(!remote.include_image && remote.images.is_empty());
        assert_eq!(reading.conversations[&(id, Service::Local)].error.as_deref(), Some("local conversation"));
        let cli = reading.conversations.get_mut(&(id, Service::Codex)).unwrap();
        assert_eq!(cli.draft, "live");
        assert!(cli.include_image && cli.page_only);
        assert_eq!(cli.images[0].png.as_ref(), b"one synthetic payload");
        assert_eq!(cli.error, None);
        let _submitted = Draft::take(cli);
        cli.resume_saved_draft();
        assert_eq!(cli.draft, "CLI draft");
        assert!(!cli.include_image && !cli.page_only && cli.images.is_empty());
    }
}
