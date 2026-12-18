//! Exercise the real submission path against a synthetic loopback provider.
use super::{Conversation, DocId, Evidence, PdfCraftApp, Service, compatible, submit, tests::sent};
use base64::Engine as _;
use serde_json::{Value, json};
use std::net::TcpListener;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

struct Fixture {
    app: PdfCraftApp,
    ctx: egui::Context,
    doc: DocId,
    wire: Receiver<Value>,
}

impl Fixture {
    fn new(replies: Vec<(u16, &'static str)>) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let (sender, wire) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, text) in replies {
                let (_, request) = compatible::tests::exchange(&listener, status, "", json!({"choices":[{"message":{"content":text}}]}));
                sender.send(request).unwrap();
            }
        });
        let ctx = egui::Context::default();
        let mut app = PdfCraftApp::for_unit_tests();
        let bytes = app.session.create_blank(200., 300., 2).unwrap();
        app.open_bytes(&ctx, "example.pdf", None, bytes.to_vec()).unwrap();
        let doc = app.active_ids().unwrap().1;
        app.reading_chat.service = Service::Compatible;
        app.reading_chat.remote.url = base;
        app.reading_chat.remote.model = "first-model".into();
        app.reading_chat.conversations.entry((doc, Service::Compatible)).or_default().search_disabled = true;
        Self { app, ctx, doc, wire }
    }

    fn chat(&self) -> &Conversation {
        &self.app.reading_chat.conversations[&(self.doc, Service::Compatible)]
    }

    fn send(&mut self, text: &str, page: usize, selection: &str) {
        self.app.reading_chat.conversations.get_mut(&(self.doc, Service::Compatible)).unwrap().draft = text.to_owned();
        submit(&mut self.app, &self.ctx, self.doc, sent(page, 0).source, Evidence::Selection(selection.into()));
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while self.chat().pending.is_some() {
            self.app.reading_chat.sync_libraries(&self.ctx, &self.app.session);
            assert!(Instant::now() < deadline, "timed out waiting for the local fixture");
            std::thread::yield_now();
        }
    }
}

#[test]
fn queued_followups_send_in_order_with_previous_answers_and_their_own_sources_and_models() {
    let mut f = Fixture::new(vec![(200, "answer-one"), (200, "answer-two"), (200, "answer-three")]);
    f.send("first question", 0, "selection-one");
    f.app.concise_reading_replies = true;
    f.app.reading_chat.remote.model = "second-model".into();
    let pixel = egui::Color32::RED;
    let png = crate::create_ui::png_from_rgba(1, 1, pixel.to_array().to_vec()).unwrap();
    let expected_image = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png));
    let image = super::PastedImage {
        png: png.into(),
        size: [1, 1],
        preview: f.ctx.load_texture("fixture", egui::ColorImage::filled([1, 1], pixel), egui::TextureOptions::LINEAR),
    };
    f.app.reading_chat.conversations.get_mut(&(f.doc, Service::Compatible)).unwrap().add_pasted_image(image).unwrap();
    f.send("second question", 1, "selection-two");
    f.app.concise_reading_replies = false;
    f.send("third question", 0, "selection-three");
    assert_eq!(f.chat().turns.len(), 1);
    assert_eq!(f.chat().queued.iter().map(|q| q.question.as_str()).collect::<Vec<_>>(), ["second question", "third question"]);
    assert!(f.chat().draft.is_empty());

    // A different PDF, service and model can be displayed while the original queue drains.
    let bytes = f.app.session.create_blank(400., 400., 1).unwrap();
    f.app.open_bytes(&f.ctx, "another.pdf", None, bytes.to_vec()).unwrap();
    let other_doc = f.app.active_ids().unwrap().1;
    f.app.reading_chat.service = Service::Local;
    f.app.reading_chat.remote.model = "later-choice".into();
    f.app.reading_chat.draft_for_page(other_doc, "a different document");
    f.settle();

    let requests: Vec<_> = (0..3).map(|_| f.wire.recv_timeout(Duration::from_secs(8)).unwrap()).collect();
    for (i, request) in requests.iter().enumerate() {
        let messages = request["messages"].as_array().unwrap();
        let payload = &messages.last().unwrap()["content"];
        let current = if i == 1 {
            assert_eq!(payload[1]["image_url"]["url"], expected_image);
            payload[0]["text"].as_str().unwrap()
        } else {
            payload.as_str().unwrap()
        };
        assert_eq!(request["model"], ["first-model", "second-model", "second-model"][i]);
        assert_eq!(messages[0]["content"].as_str().unwrap().contains("concise answer"), i == 1);
        assert!(current.contains(["first question", "second question", "third question"][i]));
        assert!(current.contains(["selection-one", "selection-two", "selection-three"][i]));
        assert_eq!(current.contains("PDF page 2"), i == 1);
        let answers: Vec<_> = messages.iter().filter(|m| m["role"] == "assistant").map(|m| m["content"].as_str().unwrap()).collect();
        assert_eq!(answers, ["answer-one", "answer-two"][..i]);
        assert!(!request["messages"].to_string().contains("a different document"));
    }
    assert!(f.chat().queued.is_empty());
    assert_eq!(f.chat().turns.len(), 3);
    assert!(f.app.reading_chat.conversations[&(other_doc, Service::Local)].turns.is_empty());
}

#[test]
fn a_failed_answer_pauses_followups_until_resumed_and_a_removed_question_is_never_sent() {
    let mut f = Fixture::new(vec![(400, "error"), (200, "answer")]);
    f.send("rejected question", 0, "one");
    f.send("withdraw this question", 1, "two");
    f.send("keep this question", 1, "three");
    f.settle();
    assert!(f.chat().queue_paused);
    assert_eq!(f.chat().turns.len(), 1);
    assert!(f.chat().turns[0].result.as_ref().unwrap().is_err());
    let chat = f.app.reading_chat.conversations.get_mut(&(f.doc, Service::Compatible)).unwrap();
    assert_eq!(chat.queued.pop_front().unwrap().question, "withdraw this question");
    chat.resume_queue(&f.ctx);
    f.settle();
    let requests: Vec<_> = (0..2).map(|_| f.wire.recv_timeout(Duration::from_secs(8)).unwrap()).collect();
    let last = requests[1]["messages"].as_array().unwrap();
    assert!(last.last().unwrap()["content"].as_str().unwrap().contains("keep this question"));
    assert!(!last.iter().any(|m| m["content"].as_str().unwrap().contains("withdraw this question")));
    assert!(f.chat().queued.is_empty());
}

#[test]
fn a_background_followup_waits_for_its_readers_file_permission() {
    use craft::ui::dialog::{PromptChoice, StandardPrompt};
    let mut f = Fixture::new(vec![(200, "first answer"), (200, "answer with notes")]);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notes.txt");
    f.app.set_right(Some(crate::RightPanel::ReadingChat));
    f.send("explain the page", 0, "source");
    f.app.reading_chat.local_sources.insert(f.doc, vec![path.clone()]);
    f.send("please check these notes", 0, "source");
    f.app.set_right(None);
    let deadline = Instant::now() + Duration::from_secs(8);
    while f.chat().turns.len() != 2 {
        f.app.prompts_pass(&f.ctx);
        f.app.reading_chat.sync_libraries(&f.ctx, &f.app.session);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    f.app.prompts_pass(&f.ctx);
    assert!(f.chat().access_requests.is_some());
    assert!(f.app.reading_chat.access_prompt.is_none());

    f.app.set_right(Some(crate::RightPanel::ReadingChat));
    while f.app.reading_chat.access_prompt.is_none() {
        f.app.prompts_pass(&f.ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    f.wire.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(f.wire.try_recv().is_err());
    std::fs::write(&path, "information only written on consent").unwrap();
    f.app.dialogs.get_mut::<StandardPrompt>().unwrap().set_choice(PromptChoice::Proceed);
    assert!(f.app.dialogs.confirm::<StandardPrompt>(&f.ctx));
    f.app.prompts_pass(&f.ctx);
    f.settle();
    let last = f.wire.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(last["messages"].to_string().contains("information only written on consent"));
}
