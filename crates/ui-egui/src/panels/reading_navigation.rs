//! Reading navigation on the left keeps the right dock available for the assistant.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pdfcraft_engine::{DocId, Document, Session};

use crate::{LeftPanel, PdfCraftApp, RightPanel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingNavigation {
    Bookmarks,
    Outline,
    Comments,
    Pages,
}

impl ReadingNavigation {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Bookmarks => "Page bookmarks",
            Self::Outline => "Outline",
            Self::Comments => "Comments",
            Self::Pages => "Page thumbnails",
        }
    }

    pub(crate) fn side(self) -> Option<RightPanel> {
        match self {
            Self::Bookmarks => None,
            Self::Outline => Some(RightPanel::Bookmarks),
            Self::Comments => Some(RightPanel::Comments),
            Self::Pages => Some(RightPanel::Pages),
        }
    }
}

type PageId = (u32, u16);
pub(crate) type SavedBookmarks = BTreeMap<String, BTreeSet<PageId>>;

/// Personal bookmarks live in the reader's settings. PDF object references follow their pages through a reorder.
#[derive(Default)]
pub(crate) struct PageBookmarks {
    pub(crate) saved: SavedBookmarks,
    open: HashMap<DocId, BTreeSet<PageId>>,
}

fn path(doc: &Document) -> Option<String> {
    let path = doc.path.as_deref()?;
    Some(std::path::absolute(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned()))
}

impl PageBookmarks {
    fn marks(&self, doc: &Document) -> Option<&BTreeSet<PageId>> {
        self.open.get(&doc.id).or_else(|| path(doc).and_then(|p| self.saved.get(&p)))
    }

    fn edit(&mut self, doc: &Document) -> &mut BTreeSet<PageId> {
        self.open.entry(doc.id).or_insert_with(|| path(doc).and_then(|p| self.saved.get(&p).cloned()).unwrap_or_default())
    }

    pub(crate) fn to_save(&self, session: &Session) -> SavedBookmarks {
        let mut saved = self.saved.clone();
        for (id, marks) in &self.open {
            if let Some(path) = session.get(*id).and_then(path) {
                store(&mut saved, path, marks.clone());
            }
        }
        saved
    }

    pub(crate) fn close(&mut self, doc: &Document) {
        if let Some(marks) = self.open.remove(&doc.id)
            && let Some(path) = path(doc)
        {
            store(&mut self.saved, path, marks);
        }
    }
}

fn store(saved: &mut SavedBookmarks, path: String, marks: BTreeSet<PageId>) {
    if marks.is_empty() {
        saved.remove(&path);
    } else {
        saved.insert(path, marks);
    }
}

impl PdfCraftApp {
    pub(crate) fn show_reading_navigation(&mut self, nav: ReadingNavigation) {
        self.all_tools_full = false;
        if let Some(index) = self.active {
            self.views[index].organize = false;
        }
        // Avoid two editable copies of the same inspector, whose selection state and widget IDs are shared.
        if nav.side().is_some_and(|side| self.right() == Some(side)) {
            self.set_right(None);
        }
        self.left = LeftPanel::Navigation(nav);
        self.set_left_open(true);
    }

    pub(crate) fn bookmark_reading_page(&mut self) {
        let Some((index, id)) = self.active_ids() else { return };
        let Some(doc) = self.session.get(id) else { return };
        let Some(&object) = doc.info.page_objects.get(self.views[index].current()) else {
            self.notify_tr("The page reference could not be read.");
            return;
        };
        self.page_bookmarks.edit(doc).insert(object);
        self.show_reading_navigation(ReadingNavigation::Bookmarks);
    }
}

pub(super) fn bookmarks(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let Some((index, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let current = app.views[index].current();
    let mut remove = None;
    let mut jump = None;
    let add = ui.button(tl!("Bookmark current page")).clicked();
    let marks = app.page_bookmarks.marks(doc);
    let pages: Vec<_> = marks
        .into_iter()
        .filter(|set| !set.is_empty())
        .flat_map(|set| doc.info.page_objects.iter().enumerate().filter(move |(_, object)| set.contains(object)))
        .collect();
    if pages.is_empty() {
        ui.weak(tl!("Your bookmarked pages appear here."));
    } else {
        egui::ScrollArea::vertical().show_rows(ui, ui.spacing().interact_size.y, pages.len(), |ui, visible| {
            for &(page, object) in &pages[visible] {
                let Some(info) = doc.info.pages.get(page) else { continue };
                let title = crate::i18n::fmt(tl!("Page {label}"), &[("label", &info.label)]);
                ui.push_id(object, |ui| {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(page == current, title).clicked() {
                            jump = Some(page);
                        }
                        if ui.small_button(tl!("Remove")).clicked() {
                            remove = Some(*object);
                        }
                    })
                });
            }
        });
    }
    if let Some(object) = remove {
        app.page_bookmarks.edit(doc).remove(&object);
    }
    if let Some(page) = jump {
        app.views[index].go_to_page(page);
    }
    if add {
        app.bookmark_reading_page();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_bookmark_follows_its_page_and_reopens_without_editing_the_pdf() {
        let pdf = pdfcraft_testkit::Pdf::new()
            .obj("<< /Type /Catalog /Pages 2 0 R >>")
            .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>")
            .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>")
            .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>")
            .build();
        let mut app = PdfCraftApp::for_unit_tests();
        app.open_bytes(&egui::Context::default(), "sample.pdf", Some("sample.pdf".to_owned()), pdf).unwrap();
        let id = app.views[0].id;
        app.bookmark_reading_page();
        let doc = app.session.get(id).unwrap();
        assert!(!doc.dirty);
        assert!(app.page_bookmarks.marks(doc).unwrap().contains(&doc.info.page_objects[0]));

        app.session.apply(id, pdfcraft_engine::Edit::MovePages { pages: vec![1], to: 0 }).unwrap();
        let doc = app.session.get(id).unwrap();
        let marks = app.page_bookmarks.marks(doc).unwrap();
        assert!(marks.contains(&doc.info.page_objects[1]));
        assert!(!marks.contains(&doc.info.page_objects[0]));

        let saved = app.page_bookmarks.to_save(&app.session);
        let restored = PageBookmarks { saved, ..Default::default() };
        assert_eq!(restored.marks(doc), Some(marks));
    }
}
