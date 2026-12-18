//! Exercise the normal request, the hosted permission dialog and the provider wire payload together.
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use craft::ui::dialog::{PromptChoice, StandardPrompt};
use serde_json::{Value, json};

use super::{DocId, Evidence, PdfCraftApp, Service, compatible, submit, tests::sent};

const PDF_TEXT: &str = "synthetic-pdf-passage";
const FILE_TEXT: &str = "synthetic-local-file-passage";
const FILE_NAME: &str = "private reading notes.txt";
const WAIT: Duration = Duration::from_secs(15);

fn ask(app: &mut PdfCraftApp, ctx: &egui::Context, id: DocId, question: &str) {
    app.reading_chat.conversations.entry((id, Service::Compatible)).or_default().draft = question.to_owned();
    submit(app, ctx, id, sent(0, 0).source, Evidence::Selection(PDF_TEXT.to_owned()));
}

fn drive_until(app: &mut PdfCraftApp, ctx: &egui::Context, id: DocId, ready: impl Fn(&PdfCraftApp) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ready(app) {
        app.prompts_pass(ctx);
        app.reading_chat.conversations.get_mut(&(id, Service::Compatible)).unwrap().update(ctx);
        assert!(Instant::now() < deadline, "request or permission dialog did not finish");
        thread::yield_now();
    }
}

fn last_result(app: &PdfCraftApp, id: DocId) -> Option<&super::Reply<String>> {
    app.reading_chat.conversations[&(id, Service::Compatible)].turns.last().unwrap().result.as_ref()
}

#[test]
fn ordinary_questions_plan_without_document_data_and_local_evidence_reaches_the_model_only_after_consent() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, wire) = mpsc::channel();
    let server = thread::spawn(move || {
        let local = r#"{"local":true,"web":null}"#;
        for content in [r#"{"local":false,"web":null}"#, "Ordinary PDF answer", local, local, "Combined answer"] {
            let response = json!({"choices":[{"message":{"content":content}}]});
            let (_, request) = compatible::tests::exchange(&listener, 200, "", response);
            tx.send(request).unwrap();
        }
    });

    let ctx = &egui::Context::default();
    let mut app = PdfCraftApp::for_unit_tests();
    let bytes = app.session.create_blank(200., 300., 1).unwrap();
    app.open_bytes(ctx, "fixture.pdf", None, bytes.to_vec()).unwrap();
    let id = app.active_ids().unwrap().1;
    app.set_right(Some(crate::RightPanel::ReadingChat));
    app.reading_chat.service = Service::Compatible;
    app.reading_chat.remote.url = base;
    app.reading_chat.remote.model = "fixture".to_owned();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(FILE_NAME);
    let question = format!("Compare this page with the notes in \"{}\".", path.display());
    let next_request = || wire.recv_timeout(WAIT).expect("the planned or final model request");
    let check_plan = |request: Value| {
        let body = request["messages"].to_string();
        for private in [PDF_TEXT, FILE_TEXT, FILE_NAME, &folder.path().to_string_lossy(), "Ordinary PDF answer"] {
            assert!(!body.contains(private), "the search planner received private evidence or conversation history");
        }
    };

    ask(&mut app, ctx, id, "Summarize this page.");
    check_plan(next_request());
    let ordinary = next_request();
    assert!(ordinary["messages"].to_string().contains(PDF_TEXT));
    assert!(!ordinary["messages"].to_string().contains(FILE_TEXT));
    drive_until(&mut app, ctx, id, |app| last_result(app, id).is_some());
    assert_eq!(last_result(&app, id).unwrap().as_deref(), Ok("Ordinary PDF answer"));

    for allow in [false, true] {
        ask(&mut app, ctx, id, &question);
        check_plan(next_request());
        drive_until(&mut app, ctx, id, |app| app.reading_chat.access_prompt.is_some());
        assert!(wire.try_recv().is_err(), "only planning is allowed before the prompt is answered");
        if allow {
            // The source first exists when consent is given, so eagerly opening it would also fail this test.
            std::fs::write(&path, FILE_TEXT).unwrap();
            app.dialogs.get_mut::<StandardPrompt>().unwrap().set_choice(PromptChoice::Proceed);
        }
        assert!(app.dialogs.confirm::<StandardPrompt>(ctx)); // Enter defaults to Deny.
        drive_until(&mut app, ctx, id, |app| last_result(app, id).is_some());
        let result = last_result(&app, id).unwrap();
        if allow {
            let combined = next_request()["messages"].to_string();
            assert!(combined.contains(PDF_TEXT) && combined.contains(FILE_TEXT));
            assert_eq!(result.as_deref(), Ok("Combined answer"));
        } else {
            assert!(result.is_err());
            assert!(wire.try_recv().is_err(), "denial must stop this lookup before any final model request");
        }
    }
    server.join().unwrap();
}
