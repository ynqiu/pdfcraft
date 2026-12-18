//! A submission owns its evidence, destination and attachments. Build its conversation
//! history only when its predecessor has finished, then run one request for this chat.
use super::{
    Connection, Conversation, DocId, Evidence, Message, PastedImage, PdfCraftApp, Politeness, Reply, RequestStep, Service, Source, Turn, announce,
    background, document_text, harness, local_consent, ollama, paper_search, search_plan, slash, sources,
};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver},
};

pub(super) struct QueuedQuestion {
    pub(super) id: u64,
    pub(super) question: String,
    source: Source,
    concise: bool,
    continue_restored: bool,
    cli_provider: Option<String>,
    images: Vec<PastedImage>,
    progress: Arc<Mutex<RequestStep>>,
    access_requests: Receiver<local_consent::Request>,
    epoch: u64,
    record_id: Option<String>,
    created_ms: i64,
    answer: Box<dyn FnOnce(Vec<Message>) -> Reply<String> + Send>,
}

impl Conversation {
    pub(super) fn resume_queue(&mut self, ctx: &egui::Context) {
        self.queue_paused = false;
        self.start_next_question(ctx);
    }

    pub(super) fn start_next_question(&mut self, ctx: &egui::Context) {
        if self.pending.is_some() || self.queue_paused {
            return;
        }
        let Some(next) = self.queued.pop_front() else { return };
        self.set_cli_provider(next.cli_provider.as_deref());
        let messages = self.request_history(next.source.generation, next.concise, next.continue_restored && self.continue_restored);
        self.progress = next.progress;
        self.access_requests = Some(next.access_requests);
        self.access_was_visible = false;
        self.access_epoch = next.epoch;
        let previews = next.images.iter().map(|img| img.preview.clone()).collect();
        self.sent_images = next.images;
        self.turns.push(Turn {
            measured_row: Default::default(),
            saved_id: next.record_id,
            created_ms: next.created_ms,
            context_allowed: true,
            question: next.question,
            previews,
            source: next.source,
            result: None,
        });
        match background(ctx, move || (next.answer)(messages)) {
            Ok(receiver) => self.pending = Some(receiver),
            Err(error) => self.finish_question(ctx, Err(error)),
        }
    }
}

/// Both the search decision and the final answer use the chosen provider. Only the
/// final call receives the reading conversation, evidence and images.
struct AnswerProvider {
    harness: Option<Reply<harness::Request>>,
    remote: Option<Connection>,
    model: String,
    effort: Option<String>,
}

impl AnswerProvider {
    fn ask(&mut self, messages: &[Message], images: &[&[u8]], document: bool, codex_search: Option<String>) -> Reply<String> {
        if let Some(request) = &mut self.harness {
            let request = request.as_mut().map_err(|e| e.clone())?;
            request.web_search = codex_search;
            request.chat(messages, images)
        } else if let Some(connection) = &self.remote {
            connection.chat(messages, images, self.effort.as_deref())
        } else {
            ollama::chat(&self.model, messages, images, document, self.effort.as_deref())
        }
    }
}

pub(super) fn submit(app: &mut PdfCraftApp, ctx: &egui::Context, id: DocId, source: Source, evidence: Evidence) {
    let key = (id, app.reading_chat.service);
    let conversation = app.reading_chat.conversations.entry(key).or_default();
    if conversation.preparing_image() {
        return;
    }
    let question = match conversation.draft.trim() {
        "" if !conversation.images.is_empty() => tl!("Explain the attached screenshot(s).").to_owned(),
        text => text.to_owned(),
    };
    if question.is_empty() {
        return;
    }
    let automatic = !conversation.search_disabled && !conversation.draft.trim().is_empty();
    let search = slash::search_query(&question).map(str::to_owned);
    if search.is_some() && !conversation.images.is_empty() {
        conversation.error = Some(tl!("Remove the screenshots to search Crossref by keyword.").to_owned());
        return;
    }
    let screenshots: Vec<_> = conversation.images.iter().map(|img| Arc::clone(&img.png)).collect();
    let job = if search.is_none() && source.image {
        match crate::reading_chat_page::snapshot(app, id, source.page) {
            Ok(render) => Some(render),
            Err(error) => {
                app.reading_chat.conversations.entry(key).or_default().error = Some(error);
                return;
            }
        }
    } else {
        None
    };
    let model = app.reading_chat.models.selected.clone();
    let destination = app.reading_chat.access_destination();
    let mut paths = app.reading_chat.local_sources.get(&id).cloned().unwrap_or_default();
    let web_query = slash::web_query(&question).map(str::to_owned);
    if web_query.is_none() && !slash::is_command(&question) && automatic {
        let mentioned = search_plan::mentioned_paths(&question);
        if !mentioned.is_empty() {
            paths = mentioned;
        }
    }
    let (access_sender, access_requests) = mpsc::channel();
    let remote = (app.reading_chat.service == Service::Compatible).then(|| app.reading_chat.remote.clone());
    let effort = app.reading_chat.selected_effort().map(str::to_owned);
    let harness = app.reading_chat.harnesses.get(app.reading_chat.service).map(|client| {
        client.request().map(|mut request| {
            request.effort.clone_from(&effort);
            request
        })
    });
    let mut provider = AnswerProvider { harness, remote, model, effort };
    let epoch = app.reading_chat.connection_epoch;
    let chat = app.reading_chat.conversations.entry(key).or_default();
    let cli_provider = app.reading_chat.harnesses.get(key.1).and_then(harness::Client::provider_id).map(str::to_owned);
    chat.set_cli_provider(cli_provider.as_deref());
    let document = source.document;
    let reference =
        if document { "Full document (page numbers below)".to_owned() } else { format!("{} (PDF page {})", source.label(), source.page + 1) };
    let reader_question = slash::prompt(&question, source.scope()).into_owned();
    let search_input = question.clone();
    // Archival order uses millisecond timestamps. Keep submissions from the same clock tick
    // in the same order as the live queue, including after reopening the transcript.
    let now = chrono::Utc::now().timestamp_millis();
    let previous = chat.queued.back().map(|q| q.created_ms).or_else(|| chat.turns.last().map(|t| t.created_ms));
    let created_ms = previous.map_or(now, |previous| now.max(previous.saturating_add(1)));
    let record =
        app.reading_chat.archives.get(&id).map(|archive| archive.record(&question, &source, app.reading_chat.service, created_ms)).transpose();
    let record_id = record.as_ref().ok().and_then(|record| record.as_ref().map(|r| r.id().to_owned()));
    let archive_events = app.reading_chat.archive_events.clone();
    let progress = Arc::new(Mutex::new(RequestStep::Reading));
    let worker_progress = Arc::clone(&progress);
    let worker_ctx = ctx.clone();
    let answer = Box::new(move |mut messages: Vec<Message>| {
        let update_progress = |step| {
            *worker_progress.lock().unwrap_or_else(|e| e.into_inner()) = step;
            worker_ctx.request_repaint();
        };
        let answer = if let Some(query) = search {
            paper_search::search(&query)
        } else {
            let plan = if let Some(query) = web_query {
                search_plan::Plan { local: false, web: Some(query) }
            } else if automatic && !slash::is_command(&search_input) {
                update_progress(RequestStep::PreparingSources);
                let decision = provider.ask(&search_plan::messages(&search_input), &[], false, None)?;
                search_plan::parse(&decision).unwrap_or_else(|_| sources::fallback_plan(&search_input))
            } else {
                search_plan::Plan { local: false, web: None }
            };
            let approved = if plan.local || !paths.is_empty() {
                local_consent::authorize(&access_sender, &worker_ctx, paths, &destination)?
            } else {
                Vec::new()
            };
            update_progress(RequestStep::Reading);
            let external = !approved.is_empty() || plan.web.is_some();
            let excerpt = match evidence.excerpt() {
                Ok(excerpt) => excerpt,
                Err(error) if external => document_text::DocumentText { text: "[PDF text unavailable]".into(), notice: Some(error) },
                Err(error) => return Err(error),
            };
            if excerpt.text.trim().is_empty() && job.is_none() && screenshots.is_empty() && !external {
                return Err(tl!("No readable text. Include the page image or run OCR.").into());
            }
            let mut question = format!("Source: {reference}.\nQuoted PDF content:\n{}", excerpt.text);
            if plan.web.is_some() {
                update_progress(RequestStep::WebSearch);
            } else if !approved.is_empty() {
                update_progress(RequestStep::PreparingSources);
            }
            let search_notice = sources::append(&mut question, &approved, &reader_question, plan.web.as_deref(), key.1)?;
            if !screenshots.is_empty() {
                if job.is_some() {
                    question.push_str("\nThe first image is the PDF page.");
                }
                question.push_str(&format!("\nThe reader attached {} screenshot(s), in paste order.", screenshots.len()));
            }
            question.push_str(&format!("\n\nReader's question:\n{reader_question}"));
            messages.push(Message::user(question));
            let png = job.map(|render| render()).transpose()?;
            let images: Vec<&[u8]> = png.as_deref().into_iter().chain(screenshots.iter().map(AsRef::as_ref)).collect();
            let codex_search = if key.1 == Service::Codex { plan.web } else { None };
            if codex_search.is_none() {
                update_progress(RequestStep::Answering);
            }
            let answer = provider.ask(&messages, &images, document, codex_search)?;
            let mut parts: Vec<_> = excerpt.notice.into_iter().chain(search_notice).collect();
            parts.push(answer);
            Ok(parts.join("\n\n"))
        }?;
        // Commit a completed answer before delivery; closing the sidebar or tab drops only the receiver.
        if !matches!(record, Ok(None)) {
            let saved = record.and_then(|record| record.map_or(Ok(()), |r| r.save(&answer))).map_err(|e| e.to_string());
            archive_events.lock().unwrap_or_else(|e| e.into_inner()).push((id, saved));
        }
        Ok(answer)
    });
    if chat.queued.is_empty() {
        chat.queue_paused = false;
    }
    let waiting = chat.pending.is_some() || !chat.queued.is_empty();
    let id = chat.next_question_id;
    chat.next_question_id = id.wrapping_add(1);
    chat.queued.push_back(QueuedQuestion {
        id,
        question,
        source,
        concise: app.concise_reading_replies,
        continue_restored: chat.continue_restored,
        cli_provider,
        images: std::mem::take(&mut chat.images),
        progress,
        access_requests,
        epoch,
        record_id,
        created_ms,
        answer,
    });
    chat.draft.clear();
    chat.error = None;
    if waiting {
        announce(ctx, tl!("Question queued").to_owned(), Politeness::Polite);
    }
    chat.start_next_question(ctx);
}
