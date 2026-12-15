//! The desktop app discovers only a file the reader has opened. An attachment can be
//! restored without write permission. Uploads start after the reader enables this PDF.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use craft::ui::runtime::access::{Politeness, announce};
use pdfcraft_engine::{DocId, Session};

use super::archive::Archive;
use super::zotero_client::Zotero;
use super::{Reply, background, poll, zotero_access, zotero_sync};

const INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Panel {
    docs: HashMap<DocId, Document>,
}

struct Document {
    path: PathBuf,
    archive: Archive,
    client: Option<Zotero>,
    uploads: bool,
    notice: Option<String>,
    pending: Option<(Action, Receiver<Reply<Updated>>)>,
    due: Instant,
}

#[derive(Clone, Copy)]
enum Action {
    Refresh,
    Enable,
    Pause,
}

struct Updated {
    client: Zotero,
    uploads: bool,
    imported: bool,
    notice: Option<String>,
}

impl Panel {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, id: DocId, path: &Path) {
        if !Zotero::recognizes(path) || ui.is_sizing_pass() {
            return;
        }
        let doc = match self.docs.entry(id) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                let Some(archive) = Archive::for_path(path) else { return };
                let doc = slot.insert(Document {
                    path: path.into(),
                    archive,
                    client: None,
                    uploads: false,
                    notice: None,
                    pending: None,
                    due: Instant::now(),
                });
                doc.start(ui.ctx(), Action::Refresh);
                doc
            }
            std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
        };
        if let Some((action, _)) = &doc.pending {
            ui.weak(if matches!(action, Action::Enable) { tl!("Confirm access in Zotero…") } else { tl!("Connecting to Zotero…") });
        } else {
            ui.horizontal_wrapped(|ui| {
                if doc.uploads {
                    ui.label(tl!("Zotero sync on"));
                    if ui.small_button(tl!("Sync now")).clicked() {
                        doc.start(ui.ctx(), Action::Refresh);
                    } else if ui.small_button(tl!("Pause")).on_hover_text(tl!("Stop adding this PDF’s conversations to Zotero.")).clicked() {
                        doc.start(ui.ctx(), Action::Pause);
                    }
                } else if ui
                    .small_button(tl!("Sync this PDF’s chats to Zotero"))
                    .on_hover_text(tl!("Add this PDF’s saved questions and answers to your personal Zotero library as notes."))
                    .clicked()
                {
                    doc.start(ui.ctx(), Action::Enable);
                } else if doc.notice.is_some() && ui.small_button(tl!("Retry reading notes")).clicked() {
                    doc.start(ui.ctx(), Action::Refresh);
                }
            });
        }
        if let Some(notice) = &doc.notice {
            ui.add(egui::Label::new(notice).wrap());
        }
    }

    pub(super) fn changed(&mut self, id: DocId) {
        if let Some(doc) = self.docs.get_mut(&id)
            && doc.uploads
        {
            doc.due = Instant::now();
        }
    }

    pub(super) fn tick(&mut self, ctx: &egui::Context, session: &Session) -> Vec<DocId> {
        let mut changed = Vec::new();
        self.docs.retain(|id, doc| {
            let open = session.get(*id).is_some_and(|pdf| pdf.allows_copying() && pdf.path.as_deref().map(Path::new) == Some(&doc.path));
            if open && doc.tick(ctx) {
                changed.push(*id);
            }
            open
        });
        changed
    }
}

impl Document {
    fn tick(&mut self, ctx: &egui::Context) -> bool {
        let mut imported = false;
        if let Some(result) = self.pending.as_ref().and_then(|(_, rx)| poll(rx)) {
            self.pending = None;
            let previous_notice = self.notice.take();
            match result {
                Ok(update) => {
                    self.client = Some(update.client);
                    self.uploads = update.uploads;
                    self.notice = update.notice;
                    imported = update.imported;
                }
                Err(error) => {
                    // Retry against a freshly verified library. The next automatic read cannot
                    // authorize writes or display a Zotero consent dialog.
                    self.client = None;
                    self.uploads = false;
                    self.notice = Some(error);
                    // A job may have imported a few records before a later operation failed.
                    imported = true;
                }
            }
            if let Some(notice) = self.notice.as_deref().filter(|s| Some(*s) != previous_notice.as_deref()) {
                announce(ctx, notice.to_owned(), Politeness::Polite);
            }
            ctx.request_repaint();
        }
        if self.pending.is_none() {
            let wait = self.due.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.start(ctx, Action::Refresh);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        imported
    }

    fn start(&mut self, ctx: &egui::Context, action: Action) {
        if self.pending.is_some() {
            return;
        }
        let path = self.path.clone();
        let archive = self.archive.clone();
        let previous = self.client.clone();
        let mut uploads = self.uploads;
        self.due = Instant::now() + INTERVAL;
        match background(ctx, move || {
            let mut client = match previous {
                Some(client) => client,
                None => {
                    let mut client = Zotero::discover(&path)?;
                    uploads = matches!(action, Action::Refresh) && zotero_access::restore(&archive, &mut client);
                    client
                }
            };
            let mut notice = None;
            match action {
                Action::Enable => {
                    client.authorize()?;
                    uploads = true;
                    notice = zotero_access::remember(&archive, &client).err();
                }
                Action::Pause => {
                    zotero_access::pause(&archive)?;
                    uploads = false;
                }
                Action::Refresh => {}
            }
            let report = if uploads { zotero_sync::sync(&client, &archive)? } else { zotero_sync::pull(&client, &archive)? };
            Ok(Updated { client, uploads, imported: report.imported, notice: notice.or(report.warning) })
        }) {
            Ok(rx) => self.pending = Some((action, rx)),
            Err(error) => self.notice = Some(error),
        }
    }
}
