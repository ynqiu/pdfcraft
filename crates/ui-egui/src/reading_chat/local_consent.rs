//! Consent for one local lookup, tied to the visible conversation and its recipient.
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use craft::host::{PickRequest, Picked};
use craft::ui::dialog::{DialogId, PromptChoice, StandardPrompt};
use egui::Context;

use super::{DocId, PdfCraftApp, Reply, Service, local_search};

pub(super) struct Request {
    paths: Vec<PathBuf>,
    destination: String,
    answer: Sender<Reply<Vec<PathBuf>>>,
}

pub(crate) struct Prompt {
    owner: (DocId, Service),
    request: Request,
    stage: Stage,
}

enum Stage {
    Dialog(DialogId),
    Picking(Receiver<Picked>),
}

fn denied() -> String {
    tl!("Local file access was not granted for this question.").to_owned()
}

fn validate(paths: &[PathBuf]) -> Reply<()> {
    if paths.len() > local_search::MAX_ROOTS {
        let limit = local_search::MAX_ROOTS.to_string();
        return Err(crate::i18n::fmt(tl!("Choose up to {limit} local sources."), &[("limit", &limit)]));
    }
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err(tl!("Choose a file or folder with an absolute path.").to_owned());
    }
    Ok(())
}

/// Runs on the model worker. No filesystem access occurs while preparing a permission request.
pub(super) fn authorize(tx: &Sender<Request>, ctx: &Context, paths: Vec<PathBuf>, destination: &str) -> Reply<Vec<PathBuf>> {
    validate(&paths)?;
    let (answer, response) = mpsc::channel();
    tx.send(Request { paths, destination: destination.to_owned(), answer }).map_err(|_| denied())?;
    ctx.request_repaint();
    response.recv().unwrap_or_else(|_| Err(denied()))
}

fn dialog(app: &mut PdfCraftApp, request: &Request) -> Stage {
    let recipient = crate::i18n::fmt(
        tl!("Matching text from these files or folders will be sent to {destination} for this question."),
        &[("destination", &request.destination)],
    );
    let mut prompt = if request.paths.is_empty() {
        StandardPrompt::custom(tl!("Choose the local files or folder to search. You can review the paths before allowing access."))
            .paragraph(recipient)
            .button(PromptChoice::Proceed, tl!("Choose files…"))
            .button(PromptChoice::Alternate, tl!("Choose a folder…"))
    } else {
        let mut prompt = StandardPrompt::custom(recipient);
        for path in &request.paths {
            // Debug formatting preserves non-UTF-8 names and escapes control characters in filenames.
            prompt = prompt.paragraph(craft_i18n::ltr(&format!("{path:?}")));
        }
        prompt.button(PromptChoice::Proceed, tl!("Allow once")).button(PromptChoice::Alternate, tl!("Choose other sources…"))
    };
    prompt = prompt
        .title(tl!("Allow local file access?"))
        .button(PromptChoice::Cancel, tl!("Deny"))
        .default_choice(PromptChoice::Cancel)
        .instance("reading-local-access");
    Stage::Dialog(app.dialogs.open(prompt))
}

fn picker(app: &mut PdfCraftApp, folder: bool) -> Stage {
    let pick = if folder {
        PickRequest::folder("reading.access.folder").title(tl!("Choose a folder…"))
    } else {
        PickRequest::open_many("reading.access.files").title(tl!("Choose files…")).filter(tl!("PDF and text files"), local_search::EXTENSIONS)
    };
    let (tx, rx) = mpsc::channel();
    app.pick_file(pick, None, move |_, ctx, picked| {
        let _ = tx.send(picked);
        ctx.request_repaint();
    });
    Stage::Picking(rx)
}

/// Takes one answer, or leaves the prompt/picker pending. Dropping an unanswered request always
/// disconnects its one-shot reply, so closing the window or switching chats also refuses access.
fn advance(app: &mut PdfCraftApp, mut prompt: Prompt) -> Option<Prompt> {
    match &prompt.stage {
        Stage::Dialog(id) => {
            let Some(result) = app.dialogs.take_by_id::<StandardPrompt>(*id) else { return Some(prompt) };
            match result.ok().map(|answer| answer.choice) {
                Some(PromptChoice::Proceed) if !prompt.request.paths.is_empty() => {
                    let _ = prompt.request.answer.send(Ok(prompt.request.paths));
                    return None;
                }
                Some(PromptChoice::Proceed) => prompt.stage = picker(app, false),
                Some(PromptChoice::Alternate) if prompt.request.paths.is_empty() => prompt.stage = picker(app, true),
                Some(PromptChoice::Alternate) => {
                    prompt.request.paths.clear();
                    prompt.stage = dialog(app, &prompt.request);
                }
                _ => return None,
            }
        }
        Stage::Picking(rx) => match rx.try_recv() {
            Ok(Picked::Paths(paths)) if !paths.is_empty() => {
                if let Err(error) = validate(&paths) {
                    let _ = prompt.request.answer.send(Err(error));
                    return None;
                }
                prompt.request.paths = paths;
                prompt.stage = dialog(app, &prompt.request);
            }
            Err(TryRecvError::Empty) => {}
            _ => return None,
        },
    }
    Some(prompt)
}

pub(crate) fn poll(app: &mut PdfCraftApp, ctx: &Context) {
    let active = app.active_ids().filter(|_| app.right() == Some(crate::RightPanel::ReadingChat)).map(|(_, doc)| (doc, app.reading_chat.service));
    let reading = &mut app.reading_chat;
    // Leaving the conversation still denies its outstanding request. A follow-up that
    // starts later in the background can wait for its own conversation to be shown.
    for (owner, chat) in &mut reading.conversations {
        let visible = Some(*owner) == active;
        if (chat.access_was_visible && !visible) || chat.access_epoch != reading.connection_epoch {
            chat.access_requests = None;
        }
        chat.access_was_visible = visible;
    }
    if let Some(prompt) = reading.access_prompt.take() {
        if Some(prompt.owner) == active
            && reading.conversations.get(&prompt.owner).is_some_and(|c| c.access_requests.is_some())
            && prompt.request.destination == reading.access_destination()
        {
            app.reading_chat.access_prompt = advance(app, prompt);
        } else if let Stage::Dialog(id) = prompt.stage {
            app.dialogs.cancel_by_id(ctx, id);
            app.dialogs.take_by_id::<StandardPrompt>(id);
        }
        return;
    }
    let Some(owner) = active else { return };
    let Some(chat) = reading.conversations.get_mut(&owner) else { return };
    let Some(rx) = &chat.access_requests else { return };
    let request = match rx.try_recv() {
        Ok(request) => request,
        Err(TryRecvError::Disconnected) => {
            chat.access_requests = None;
            return;
        }
        Err(TryRecvError::Empty) => return,
    };
    if request.destination == reading.access_destination() {
        let stage = dialog(app, &request);
        app.reading_chat.access_prompt = Some(Prompt { owner, request, stage });
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RightPanel;

    #[test]
    fn worker_receives_only_an_explicit_grant_for_the_active_chat_and_its_listed_paths() {
        let ctx = &Context::default();
        let mut app = PdfCraftApp::for_unit_tests();
        let bytes = app.session.create_blank(200., 300., 1).unwrap();
        app.open_bytes(ctx, "fixture.pdf", None, bytes.to_vec()).unwrap();
        let owner = (app.active_ids().unwrap().1, app.reading_chat.service);
        let path = std::env::temp_dir().join("permission fixture");
        let destination = app.reading_chat.access_destination();
        for action in ["allow", "default", "escape", "leave chat"] {
            app.set_right(Some(RightPanel::ReadingChat));
            let (tx, rx) = mpsc::channel();
            let paths = vec![path.clone()];
            let recipient = destination.clone();
            let worker_ctx = ctx.clone();
            let worker = std::thread::spawn(move || authorize(&tx, &worker_ctx, paths, &recipient));
            let (inbox, requests) = mpsc::channel();
            inbox.send(rx.recv().unwrap()).unwrap();
            app.reading_chat.conversations.entry(owner).or_default().access_requests = Some(requests);
            poll(&mut app, ctx);
            let prompt = app.reading_chat.access_prompt.as_ref().unwrap();
            let Stage::Dialog(id) = prompt.stage else { panic!("expected a permission dialog") };
            assert!(!worker.is_finished());
            match action {
                "allow" => {
                    app.dialogs.get_mut_by_id::<StandardPrompt>(id).unwrap().set_choice(PromptChoice::Proceed);
                    assert!(app.dialogs.confirm_by_id(ctx, id));
                }
                "default" => assert!(app.dialogs.confirm_by_id(ctx, id)),
                "escape" => assert!(app.dialogs.cancel_by_id(ctx, id)),
                _ => app.set_right(None),
            }
            poll(&mut app, ctx);
            let result = worker.join().unwrap();
            if action == "allow" {
                assert_eq!(result.unwrap(), vec![path.clone()]);
            } else {
                assert!(result.is_err());
            }
            assert!(app.reading_chat.access_prompt.is_none());
        }
    }
}
