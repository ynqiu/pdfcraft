//! Snapshot tests of every side panel (M3): each panel opens on one synthetic document and its
//! AccessKit tree (the roles, labels, values and states a screen reader gets) is compared with a
//! text file in `tests/snapshots/`. Text rather than pixels: with the reported OS pinned (shortcut
//! labels follow it) it is the same on every platform and GPU, it is not an asset (clean-room.md and licences.md),
//! and a reviewer can read a change in the diff. Positions are left out, so moving a widget is not
//! a change but adding, removing or renaming one is.
//!
//! `UPDATE_SNAPSHOTS=1 cargo test -p pdfcraft-ui-egui --test it panel_snapshots` rewrites the files.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use pdfcraft_engine::Session;
use pdfcraft_ui_egui::{PdfCraftApp, RightPanel};

use crate::support;
use crate::support::AppHarness as _;

/// Two pages with something for every panel: bookmarks, a layer, an attachment, a text field, an
/// unsigned signature field, a comment and a structure tree.
fn fixture() -> Vec<u8> {
    let page1 = "/P << /MCID 0 >> BDC BT /F1 18 Tf 72 720 Td (Panel sample) Tj ET EMC\n\
                 /OC /L1 BDC BT /F1 10 Tf 72 690 Td (Draft notes) Tj ET EMC\n";
    let page2 = "BT /F1 12 Tf 72 720 Td (Second page sample text) Tj ET\n";
    let objs: Vec<String> = vec![
        // 1 catalog
        "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /OCProperties << /OCGs [9 0 R] /D << /ON [9 0 R] /Order [9 0 R] >> >> \
         /Names << /EmbeddedFiles << /Names [(notes.txt) 11 0 R] >> >> /AcroForm << /Fields [12 0 R 13 0 R] >> \
         /MarkInfo << /Marked true >> /StructTreeRoot 15 0 R >>"
            .into(),
        // 2 page tree, 3 and 4 its pages
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>".into(),
        "<< /Type /Page /Parent 2 0 R /Contents 17 0 R /StructParents 0 /Resources << /Font << /F1 5 0 R >> /Properties << /L1 9 0 R >> >> \
         /Annots [12 0 R 13 0 R 14 0 R] >>"
            .into(),
        "<< /Type /Page /Parent 2 0 R /Contents 18 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        // 5 font
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        // 6 outline, 7 and 8 its items
        "<< /Type /Outlines /First 7 0 R /Last 8 0 R /Count 2 >>".into(),
        "<< /Title (Introduction) /Parent 6 0 R /Next 8 0 R /Dest [3 0 R /Fit] >>".into(),
        "<< /Title (Details) /Parent 6 0 R /Prev 7 0 R /Dest [4 0 R /Fit] >>".into(),
        // 9 layer
        "<< /Type /OCG /Name (Draft notes) >>".into(),
        // 10 embedded file, 11 its file specification
        "<< /Type /EmbeddedFile /Length 5 >>\nstream\nhello\nendstream".into(),
        "<< /Type /Filespec /F (notes.txt) /UF (notes.txt) /EF << /F 10 0 R >> >>".into(),
        // 12 text field, 13 signature field, 14 comment
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 600 272 624] /P 3 0 R /F 4 >>".into(),
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Approval) /Rect [72 520 272 560] /P 3 0 R /F 4 >>".into(),
        "<< /Type /Annot /Subtype /Text /Rect [400 700 420 720] /P 3 0 R /T (Reviewer) /Contents (Check this heading) \
         /M (D:20260101120000Z) /CreationDate (D:20260101120000Z) >>"
            .into(),
        // 15 structure tree root, 16 its paragraph
        "<< /Type /StructTreeRoot /K [16 0 R] /ParentTree << /Nums [0 [16 0 R]] >> >>".into(),
        "<< /S /P /P 15 0 R /Pg 3 0 R /K 0 >>".into(),
        // 17 and 18 page contents
        format!("<< /Length {} >>\nstream\n{page1}endstream", page1.len()),
        format!("<< /Length {} >>\nstream\n{page2}endstream", page2.len()),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn harness(panel: &'static str) -> Harness<'static, PdfCraftApp> {
    let bytes = fixture();
    // Shortcut labels follow the reported OS ("Ctrl+B" against "⌘B"), so pin it rather than rely
    // on kittest's default; the snapshots then match on every host.
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_os(egui::os::OperatingSystem::Nix).build_eframe(move |cc| {
        crate::support::install_runtime(&cc.egui_ctx);
        {
            let mut app = crate::control::new_app();
            app.set_option(&egui::Context::default(), "language", "en").unwrap();
            app.open_bytes(&egui::Context::default(), "panels.pdf", None, bytes).expect("opens");
            app.set_option(&egui::Context::default(), "panel", panel).unwrap();
            app
        }
    });
    h.run_steps(6);
    h
}

/// The dock names the active panel by its title.
fn panel<'h>(h: &'h Harness<'static, PdfCraftApp>, label: &'static str) -> Node<'h> {
    h.get_by_role_and_label(Role::TabPanel, label)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reading_assistant_configuration_snapshot() {
    // The settings list includes each installed assistant. Give this snapshot a fixed set
    // without changing PATH for the other integration tests running in this process.
    const FIXTURE: &str = "PDFCRAFT_TEST_READING_SNAPSHOT";
    if std::env::var_os(FIXTURE).is_none() {
        let bin = tempfile::tempdir().unwrap();
        for name in ["codex", "claude", "opencode"] {
            let path = bin.path().join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&path, []).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(FIXTURE, "1")
            .env("PATH", bin.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let (h, name) = open(RightPanel::ReadingChat);
    assert_eq!(support::right(h.state()), Some(RightPanel::ReadingChat));
    check(&h, name, "Reading assistant").unwrap_or_else(|difference| panic!("{difference}"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reading_assistant_scope_switches_between_document_and_page_from_the_keyboard() {
    let mut h = harness("reading_chat");
    let checkbox = |h: &Harness<'static, PdfCraftApp>| h.get_by_role_and_label(Role::CheckBox, "Full document").accesskit_node().toggled();
    assert_eq!(checkbox(&h), Some(Toggled::True));
    assert!(h.query_by_role_and_label(Role::Button, "Attach image").is_none());
    h.get_by_role_and_label(Role::CheckBox, "Full document").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert_eq!(checkbox(&h), Some(Toggled::False));
    assert!(h.query_by_role_and_label(Role::Button, "Attach image").is_some());
    assert!(h.query_by(|n| n.role() == Role::Label && n.value().as_deref() == Some("Page 1 · Page text")).is_some());
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert_eq!(checkbox(&h), Some(Toggled::True));
    assert!(h.query_by_role_and_label(Role::Button, "Attach image").is_none());
    let concise = |h: &Harness<'static, PdfCraftApp>| h.get_by_role_and_label(Role::CheckBox, "Concise").accesskit_node().toggled();
    assert_eq!(concise(&h), Some(Toggled::False));
    h.get_by_role_and_label(Role::CheckBox, "Concise").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(3);
    assert_eq!(concise(&h), Some(Toggled::True));
    assert_eq!(checkbox(&h), Some(Toggled::True), "reply length and source scope are independent");
    let saved = h.state().settings_snapshot();
    let mut restored = harness("reading_chat");
    restored.state_mut().apply_settings(&saved);
    restored.run_steps(3);
    assert_eq!(concise(&restored), Some(Toggled::True));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn choosing_an_effort_from_settings_returns_focus_and_reopens_with_one_checked_option() {
    let mut h = harness("reading_chat");
    let lang = pdfcraft_ui_egui::i18n::Lang::EN;
    open_provider_settings(&mut h, lang);
    open_manual_model_id(&mut h, lang);
    h.get_by_role_and_label(Role::TextInput, "Model ID").scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(Role::TextInput, "Model ID").click();
    h.run_steps(2);
    h.event(egui::Event::Paste("example-model".into()));
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Model ID").value().as_deref(), Some("example-model"));

    let trigger = "Reasoning effort";
    h.get_by_role_and_label(Role::Button, trigger).scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(Role::Button, trigger).click();
    h.run_steps(4);
    let level = h.get_by_role_and_label(Role::MenuItemRadio, "max");
    assert_eq!(level.accesskit_node().toggled(), Some(Toggled::False));
    level.scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(Role::MenuItemRadio, "max").focus();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);

    assert!(h.query_by_role_and_label(Role::MenuItemRadio, "max").is_none());
    let button = h.get_by_role_and_label(Role::Button, trigger);
    assert!(button.is_focused());
    assert_eq!(button.value().as_deref(), Some("max"));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let checked: Vec<_> = h.query_all_by_role(Role::MenuItemRadio).filter(|n| n.accesskit_node().toggled() == Some(Toggled::True)).collect();
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0].accesskit_node().label().as_deref(), Some("max"));
}

/// One line per node that says something: layout containers are skipped (their children move up a
/// level) and text runs repeat their label.
fn describe(node: &Node<'_>, depth: usize, out: &mut String) {
    let n = node.accesskit_node();
    let quiet = n.role() == Role::GenericContainer && n.label().is_none() && n.value().is_none();
    let next = if quiet || n.role() == Role::TextRun {
        depth
    } else {
        let mut line = format!("{:indent$}{:?}", "", n.role(), indent = depth * 2);
        if let Some(l) = n.label() {
            line.push_str(&format!(" {l:?}"));
        }
        if let Some(v) = n.value().filter(|v| !v.is_empty() && Some(v) != n.label().as_ref()) {
            line.push_str(&format!(" = {v:?}"));
        }
        match n.toggled() {
            Some(Toggled::True) => line.push_str(" [on]"),
            Some(Toggled::False) => line.push_str(" [off]"),
            Some(Toggled::Mixed) => line.push_str(" [mixed]"),
            None => {}
        }
        if n.is_selected() == Some(true) {
            line.push_str(" [selected]");
        }
        if n.is_disabled() {
            line.push_str(" [disabled]");
        }
        out.push_str(&line);
        out.push('\n');
        depth + 1
    };
    if n.role() == Role::TextRun {
        return;
    }
    for c in node.children() {
        describe(&c, next, out);
    }
}

/// Compares the panel with `tests/snapshots/panel_<name>.txt`, or writes it with `UPDATE_SNAPSHOTS`.
fn check(h: &Harness<'static, PdfCraftApp>, name: &str, label: &'static str) -> Result<(), String> {
    let mut got = String::new();
    describe(&panel(h, label), 0, &mut got);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("panel_{name}.txt"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
        return Ok(());
    }
    match std::fs::read_to_string(&path) {
        Ok(want) if want == got => Ok(()),
        Ok(want) => Err(format!(
            "{name} panel differs from {}
--- want
{want}
--- got
{got}",
            path.display()
        )),
        Err(e) => Err(format!(
            "{}: {e}
--- got
{got}",
            path.display()
        )),
    }
}

/// Every panel, in the order of the rail.
const ALL: &[RightPanel] = &[
    RightPanel::Comments,
    RightPanel::Bookmarks,
    RightPanel::Pages,
    RightPanel::Fields,
    RightPanel::Layers,
    RightPanel::Attachments,
    RightPanel::Signatures,
    RightPanel::Accessibility,
    RightPanel::Tags,
    RightPanel::Search,
    RightPanel::Compare,
    #[cfg(not(target_arch = "wasm32"))]
    RightPanel::ReadingChat,
];

#[cfg(not(target_arch = "wasm32"))]
fn open_provider_settings(h: &mut Harness<'static, PdfCraftApp>, lang: pdfcraft_ui_egui::i18n::Lang) {
    use pdfcraft_ui_egui::i18n::tr;
    h.get_by_role_and_label(Role::Button, tr(lang, "Model settings")).click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, tr(lang, "OpenAI-compatible")).click();
    h.run_steps(3);
}

#[cfg(not(target_arch = "wasm32"))]
fn open_manual_model_id(h: &mut Harness<'static, PdfCraftApp>, lang: pdfcraft_ui_egui::i18n::Lang) {
    use pdfcraft_ui_egui::i18n::tr;
    if h.query_by_role_and_label(Role::TextInput, tr(lang, "Model ID")).is_none() {
        let manual = tr(lang, "Enter a model ID manually");
        h.get_by_label(manual).scroll_to_me();
        h.run_steps(12);
        h.get_by_label(manual).click();
        h.run_steps(12);
    }
}

/// Opens `p` with something in it and names its snapshot. No wildcard on purpose: a new
/// `RightPanel` stops this file compiling until it is set up here (and listed in [`ALL`]).
fn open(p: RightPanel) -> (Harness<'static, PdfCraftApp>, &'static str) {
    let name = match p {
        RightPanel::Comments => "comments",
        RightPanel::Bookmarks => "bookmarks",
        RightPanel::Pages => "pages",
        RightPanel::Fields => "fields",
        RightPanel::Layers => "layers",
        RightPanel::Attachments => "attachments",
        RightPanel::Signatures => "signatures",
        RightPanel::Tags => "tags",
        #[cfg(not(target_arch = "wasm32"))]
        RightPanel::ReadingChat => {
            // The configured-service form has the same controls regardless of the computer's installed Ollama models.
            let mut h = harness("reading_chat");
            open_provider_settings(&mut h, pdfcraft_ui_egui::i18n::Lang::EN);
            h.get_by_role_and_label(Role::TextInput, "Base URL").click();
            h.run_steps(1);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.run_steps(1);
            h.event(egui::Event::Text("https://example.invalid/v1".into()));
            h.run_steps(3);
            return (h, "reading_chat");
        }
        RightPanel::Accessibility => {
            let mut h = harness("none");
            assert!(h.execute("a11y.check"));
            h.run_steps(2);
            h.get_by_label("Start Checking").click();
            h.run_steps(3);
            return (h, "accessibility");
        }
        RightPanel::Search => {
            let mut h = harness("none");
            assert!(h.execute("edit.advanced_search"));
            h.run_steps(2);
            h.state_mut().views[0].find.as_mut().expect("Advanced Search opens a search").query = "sample".into();
            support::wait_until(&mut h, "both pages searched", |app| app.views[0].find.as_ref().is_some_and(|f| f.matches.len() == 2));
            // Each page is searched as its text arrives, and the match made current is the first
            // one found: page 2's when its text comes first. Searched again with both pages read,
            // as a new query is, the current match is the first from the page in view.
            h.state_mut().views[0].rerun_find();
            h.run_steps(2);
            return (h, "search");
        }
        RightPanel::Compare => {
            let s = Session::new();
            let old = s.create_from_text("t", "Delivery within five days. Returns accepted.").unwrap().to_vec();
            let new = s.create_from_text("t", "Delivery within three days. Returns accepted for a week.").unwrap().to_vec();
            let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |cc| {
                crate::support::install_runtime(&cc.egui_ctx);
                {
                    let mut app = crate::control::new_app();
                    app.set_option(&egui::Context::default(), "language", "en").unwrap();
                    app.open_bytes(&egui::Context::default(), "old.pdf", None, old.clone()).unwrap();
                    app.open_bytes(&egui::Context::default(), "new.pdf", None, new.clone()).unwrap();
                    app
                }
            });
            h.run_steps(4);
            assert!(h.execute("doc.compare"));
            h.run_steps(2);
            h.get_by_label("Compare").click();
            h.run_steps(3);
            return (h, "compare");
        }
    };
    (harness(name), name)
}

/// Every panel matches its snapshot. All of them are checked before failing, so one run shows
/// every panel a change touched.
#[ignore = "known gap of the egui-to-craft port: see docs/port-known-gaps.md"]
#[test]
fn every_panel_matches_its_snapshot() {
    let mut failures = Vec::new();
    for &p in ALL {
        let (h, name) = open(p);
        assert_eq!(crate::support::right(h.state()), Some(p), "{name} opens its own panel");
        let label = match p {
            RightPanel::Comments => "Comments",
            RightPanel::Bookmarks => "Bookmarks",
            RightPanel::Pages => "Page thumbnails",
            RightPanel::Fields => "Form fields",
            RightPanel::Layers => "Layers",
            RightPanel::Attachments => "Attachments",
            RightPanel::Signatures => "Signatures",
            RightPanel::Accessibility => "Accessibility Checker",
            RightPanel::Tags => "Tags",
            RightPanel::Search => "Search",
            RightPanel::Compare => "Compare",
            #[cfg(not(target_arch = "wasm32"))]
            RightPanel::ReadingChat => "Reading assistant",
        };
        if let Err(e) = check(&h, name, label) {
            failures.push(e);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} panels differ (UPDATE_SNAPSHOTS=1 rewrites them)

{}",
        failures.len(),
        ALL.len(),
        failures.join(
            "

"
        )
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reading_assistant_paste_from_a_menu_and_a_keyboard_stays_in_the_focused_input() {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_os(egui::os::OperatingSystem::Mac).build_eframe(|cc| {
        support::install_runtime(&cc.egui_ctx);
        craft::ui::testing::windows::set_os(&cc.egui_ctx, craft::host::target::Os::Mac);
        let mut app = support::inline_app();
        app.set_option(&cc.egui_ctx, "language", "en").unwrap();
        app.open_bytes(&cc.egui_ctx, "test.pdf", None, fixture()).unwrap();
        app.set_option(&cc.egui_ctx, "panel", "reading_chat").unwrap();
        app
    });
    h.run_steps(6);
    open_provider_settings(&mut h, pdfcraft_ui_egui::i18n::Lang::EN);
    open_manual_model_id(&mut h, pdfcraft_ui_egui::i18n::Lang::EN);
    let id = h.state().views[0].id;
    let generation = h.state().session.get(id).unwrap().edit_generation();

    for (role, label, text, menu) in [
        (Role::TextInput, "Base URL", "https://example.invalid/v1", true),
        (Role::PasswordInput, "API key (optional)", "example-only", false),
        (Role::TextInput, "Model ID", "example-model", true),
        (Role::MultilineTextInput, "Question", "Explain this page", false),
    ] {
        h.get_by_role_and_label(role, label).scroll_to_me();
        h.run_steps(12);
        h.get_by_role_and_label(role, label).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(2);
        if menu {
            support::fire_menu(&mut h, "edit.paste");
            assert!(support::asked_for_the_clipboard(&h), "menu requests the platform paste for {label}");
        }
        // The macOS menu and keyboard integration both deliver the same event.
        h.event(egui::Event::Paste(text.into()));
        h.run_steps(3);
        let shown = h.get_by_role_and_label(role, label).value();
        if role == Role::PasswordInput {
            assert!(shown.is_none(), "a password field exposes no AX value");
        } else {
            assert_eq!(shown.as_deref(), Some(text), "the intended field contains the paste");
        }
        assert_eq!(h.state().session.get(id).unwrap().edit_generation(), generation);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_pasted_screenshot_appears_only_in_the_focused_question_and_leaves_the_document_untouched() {
    use std::sync::Arc;
    let mut h = harness("reading_chat");
    let doc = h.state().views[0].id;
    let generation = h.state().session.get(doc).unwrap().edit_generation();
    let pixels = Arc::new(egui::ColorImage::filled([48, 24], egui::Color32::LIGHT_BLUE));
    let remove = "Remove screenshot";
    open_provider_settings(&mut h, pdfcraft_ui_egui::i18n::Lang::EN);
    open_manual_model_id(&mut h, pdfcraft_ui_egui::i18n::Lang::EN);
    h.get_by_role_and_label(Role::TextInput, "Model ID").scroll_to_me();
    h.run_steps(12);
    h.get_by_role_and_label(Role::TextInput, "Model ID").click();
    h.run_steps(2);
    h.event(egui::Event::PasteImage(Arc::clone(&pixels)));
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, remove).is_none());

    h.get_by_role_and_label(Role::MultilineTextInput, "Question").click();
    h.run_steps(2);
    h.event(egui::Event::Paste("Describe these pixels".into()));
    h.run_steps(2);
    support::fire_menu(&mut h, "edit.paste");
    assert!(support::asked_for_the_clipboard(&h));
    h.event(egui::Event::PasteImage(pixels));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.query_by_role_and_label(Role::Button, remove).is_none() && std::time::Instant::now() < deadline {
        h.run_steps(1);
        std::thread::yield_now();
    }
    h.get_by_role_and_label(Role::Button, remove).click();
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::Button, remove).is_none());
    assert_eq!(h.get_by_role_and_label(Role::MultilineTextInput, "Question").value().as_deref(), Some("Describe these pixels"));
    assert_eq!(h.state().session.get(doc).unwrap().edit_generation(), generation);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reading_assistant_ime_caret_follows_the_marked_text_on_screen() {
    use egui::{Event, ImeEvent, Pos2, Shape};

    fn caret(h: &Harness<'_, PdfCraftApp>) -> Pos2 {
        let ime = h.output().platform_output.ime.as_ref().expect("the question owns the IME");
        let rect = ime.cursor_rect;
        fn paints_caret(shape: &Shape, caret: Pos2) -> bool {
            match shape {
                Shape::Vec(parts) => parts.iter().any(|part| paints_caret(part, caret)),
                Shape::LineSegment { points: [a, b], stroke } => {
                    (a.x - b.x).abs() < 1.0 && (a.x - caret.x).abs() <= 1.0 && (a.y.min(b.y)..=a.y.max(b.y)).contains(&caret.y) && !stroke.is_empty()
                }
                Shape::Rect(r) => r.rect.width() <= 3.0 && r.rect.expand(1.0).contains(caret) && r.fill != egui::Color32::TRANSPARENT,
                _ => false,
            }
        }
        assert!(
            h.output().shapes.iter().any(|s| s.clip_rect.contains(rect.center()) && paints_caret(&s.shape, rect.center())),
            "the visible caret and the candidate window anchor agree"
        );
        rect.center()
    }

    for (marked, wraps) in [("shuru", false), ("输入法正在组合中文输入法正在组合中文输入法正在组合中文", true)] {
        let mut h = harness("reading_chat");
        h.get_by_role_and_label(Role::MultilineTextInput, "Question").click();
        h.run_steps(2);
        h.event(Event::Text("已输入的中文".into()));
        h.run_steps(1);
        let initial = caret(&h);
        let length = marked.chars().count();
        let middle = 2;
        let mut preedit = |index| {
            h.event(Event::Ime(ImeEvent::Preedit { text: marked.into(), active_range_chars: Some(index..index) }));
            h.run_steps(1);
            caret(&h)
        };
        let end = preedit(length);
        let inside = preedit(middle);
        h.event(Event::Ime(ImeEvent::Commit(marked.into())));
        h.run_steps(1);
        let committed = caret(&h);
        assert_eq!(h.get_by_role_and_label(Role::MultilineTextInput, "Question").value().as_deref(), Some(format!("已输入的中文{marked}").as_str()));
        assert_eq!(committed.y > initial.y + 1.0, wraps, "the fixture exercises the intended line");
        assert!(end.distance(committed) <= 1.0, "preedit should end on the same glyph as its commit: {end:?} vs {committed:?}");
        for _ in middle..length {
            h.key_press(egui::Key::ArrowLeft);
            h.run_steps(1);
        }
        let committed_inside = caret(&h);
        assert!(
            inside.distance(committed_inside) <= 1.0,
            "the active character range places the caret inside the preedit: {inside:?} vs {committed_inside:?}"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod reading_layout {
    use super::*;
    use craft::behavior::dock::{Action, Permissions};
    use pdfcraft_ui_egui::i18n::{Lang, tr};
    use pdfcraft_ui_egui::side_panels::PanelId;
    use std::sync::Arc;

    fn composer(h: &Harness<'static, PdfCraftApp>, lang: Lang) -> egui::Rect {
        let panel = panel(h, tr(lang, "Reading assistant")).rect();
        let visible = panel.intersect(h.ctx.viewport_rect());
        let question = h.get_by_role_and_label(Role::MultilineTextInput, tr(lang, "Question")).rect();
        let send = h.get_by_role_and_label(Role::Button, tr(lang, "Send"));
        let controls = [
            ("Question", question),
            ("Full document", h.get_by_role_and_label(Role::CheckBox, tr(lang, "Full document")).rect()),
            ("Concise", h.get_by_role_and_label(Role::CheckBox, tr(lang, "Concise")).rect()),
            ("Switch model", h.get_by_role_and_label(Role::Button, tr(lang, "Switch model")).rect()),
            ("Send", send.rect()),
        ];
        for (i, (name, rect)) in controls.iter().copied().enumerate() {
            assert!(rect.is_positive() && visible.contains_rect(rect), "{name} at {rect:?} must fit in the visible dock {visible:?}");
            for (other, bounds) in &controls[..i] {
                assert!(!rect.intersects(*bounds), "{name} at {rect:?} overlaps {other} at {bounds:?}");
            }
        }
        assert!(!send.accesskit_node().is_disabled(), "the configured model and nonempty question enable Send");
        question
    }

    fn check_layout(code: &'static str) {
        let lang = Lang::from_code(code).expect("the tested catalog is present");
        let large = egui::vec2(1562.0, 1022.0);
        let mut h = Harness::builder().with_size(large).with_os(egui::os::OperatingSystem::Mac).build_eframe(move |cc| {
            support::install_runtime(&cc.egui_ctx);
            craft::ui::testing::windows::set_os(&cc.egui_ctx, craft::host::target::Os::Mac);
            let mut app = support::inline_app();
            app.set_option(&cc.egui_ctx, "language", code).unwrap();
            app.open_bytes(&cc.egui_ctx, "test.pdf", None, fixture()).unwrap();
            app.set_option(&cc.egui_ctx, "panel", "reading_chat").unwrap();
            app
        });
        h.run_steps(6);
        open_provider_settings(&mut h, lang);
        let settings_left = h.get_by_role_and_label(Role::TextInput, tr(lang, "Base URL")).rect().left();
        h.get_by_role_and_label(Role::Button, tr(lang, "Done")).click();
        h.run_steps(3);
        let no_model = tr(lang, "No model selected");
        let status = h.get_by(|n| n.role() == Role::Label && n.value().as_deref() == Some(no_model)).rect();
        assert!((status.left() - settings_left).abs() < 2.0, "the empty status starts at the settings margin");
        assert!(h.query_by_role_and_label(Role::Button, no_model).is_none());
        h.get_by_role_and_label(Role::Button, tr(lang, "Model settings")).click();
        h.run_steps(3);
        open_manual_model_id(&mut h, lang);
        let address = format!("https://{}example.invalid/v1", "very-long-provider-subdomain.".repeat(6));
        let model = format!("example/{}", "very-long-deployment-name-".repeat(8));
        let draft = "请解释本页论证并标出证据。 Compare the alternatives on this page.\n".repeat(16);
        for (role, name, text) in
            [(Role::TextInput, "Base URL", &address), (Role::TextInput, "Model ID", &model), (Role::MultilineTextInput, "Question", &draft)]
        {
            h.get_by_role_and_label(role, tr(lang, name)).click();
            h.run_steps(2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.run_steps(2);
            h.event(egui::Event::Paste(text.clone()));
            h.run_steps(3);
            assert_eq!(h.get_by_role_and_label(role, tr(lang, name)).value().as_ref(), Some(text));
        }
        assert!(
            support::step_until(&mut h, |h| {
                h.query_by_role_and_label(Role::Button, tr(lang, "Send")).is_some_and(|n| !n.accesskit_node().is_disabled())
            }),
            "page text is ready to send"
        );
        composer(&h, lang);

        // Resize the window and then its right column just as a user can with the dock divider.
        h.set_size(egui::vec2(1024.0, 650.0));
        h.run_steps(6);
        composer(&h, lang);
        Arc::make_mut(&mut h.state_mut().dock).apply(Action::resize_column(PanelId::ReadingChat, 238.0), false, |_| Permissions::ALL).unwrap();
        h.run_steps(6);
        let dock = panel(&h, tr(lang, "Reading assistant")).rect();
        assert!(dock.width() <= 245.0, "the narrow-column test needs its requested dock width, got {dock:?}");
        composer(&h, lang);

        h.get_by_role_and_label(Role::Button, tr(lang, "Done")).click();
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::TextInput, tr(lang, "Model ID")).is_none());
        let edit = h.get_by_role_and_label(Role::Button, tr(lang, "Model settings")).rect();
        let current = h.get_by_role_and_label(Role::Button, &model).rect();
        assert!(dock.contains_rect(edit) && dock.contains_rect(current), "the setting and model name fit in the header");
        assert!(current.right() <= edit.left() && current.y_range().intersects(edit.y_range()), "the setting and model share one row");
        composer(&h, lang);
        h.get_by_role_and_label(Role::Button, &model).click();
        h.run_steps(4);
        let model_picker = h.get_by_role_and_label(Role::Button, tr(lang, "API model"));
        assert_eq!(model_picker.value().as_ref(), Some(&model));
        assert!((current.left() - model_picker.rect().left()).abs() < 2.0, "the model name and its settings use the same left margin");

        // At a smaller height the settings extend beyond their own viewport. Scroll through
        // them with the pointer over the controls and leave the composer available the whole time.
        h.set_size(egui::vec2(900.0, 500.0));
        h.run_steps(6);
        let question = composer(&h, lang);
        let url = tr(lang, "Base URL");
        let url_before = h.get_by_role_and_label(Role::TextInput, url).rect();
        let service_button = h.get_by_role_and_label(Role::Button, tr(lang, "Local Ollama")).rect();
        h.hover_at(service_button.center());
        h.run_steps(1);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -500.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(30);
        let url_after = h.query_by_role_and_label(Role::TextInput, url).map(|n| n.rect());
        assert!(url_after.is_none_or(|r| r.top() < url_before.top() - 5.0), "settings must scroll: {url_before:?} to {url_after:?}");
        h.get_by_role_and_label(Role::Button, tr(lang, "API model")).scroll_to_me();
        h.run_steps(20);
        let picker = h.get_by_role_and_label(Role::Button, tr(lang, "API model")).rect();
        let dock = panel(&h, tr(lang, "Reading assistant")).rect();
        assert!(dock.contains_rect(picker) && picker.bottom() <= question.top(), "the model picker is reachable above the composer: {picker:?}");
        assert_eq!(composer(&h, lang), question, "scrolling the settings cannot move the composer");
        assert_eq!(h.get_by_role_and_label(Role::MultilineTextInput, tr(lang, "Question")).value().as_ref(), Some(&draft));
    }

    #[test]
    fn reading_assistant_composer_remains_visible_with_open_settings() {
        check_layout("en");
    }

    #[test]
    fn reading_assistant_composer_remains_visible_in_simplified_chinese() {
        if Lang::from_code("zh-hans").is_some() {
            check_layout("zh-hans");
        }
    }
}
