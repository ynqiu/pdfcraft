//! Reading-order text from the submitted PDF revision, extracted on the chat worker.
use pdfcraft_engine::export::ExportSource;
use pdfcraft_render::PageRenderer;

use super::Reply;

// Leave room for the question, history and JSON encoding within a local assistant's 256 KiB request.
const MAX_DOCUMENT_BYTES: usize = 192 * 1024;

pub(super) struct DocumentText {
    pub(super) text: String,
    pub(super) notice: Option<String>,
}

pub(super) fn extract(source: ExportSource) -> Reply<DocumentText> {
    extract_with_limit(source, MAX_DOCUMENT_BYTES)
}

fn extract_with_limit(source: ExportSource, limit: usize) -> Reply<DocumentText> {
    let mut renderer = PageRenderer::new(source.bytes, source.config);
    let mut text = String::new();
    let mut missing = 0;
    let mut readable = false;
    for page in 0..source.pages {
        let heading = format!("[PDF page {}]\n", page + 1);
        let layer = renderer.filtered_text(page, Default::default());
        let (passage, partial) = match layer {
            Ok(layer) => (layer.plain_text(), layer.truncated),
            Err(_) => (String::new(), false),
        };
        let passage = passage.trim();
        let status = if passage.is_empty() {
            "[No readable page text]\n"
        } else if partial {
            "[Page text is incomplete]\n"
        } else {
            ""
        };
        let added = heading.len() + status.len() + passage.len() + 2;
        if added > limit.saturating_sub(text.len()) {
            return Err(tl!("The document is too long to send in full. Turn off Full document to ask about a page or selection.").into());
        }
        readable |= !passage.is_empty();
        missing += usize::from(!status.is_empty());
        text.push_str(&heading);
        text.push_str(status);
        text.push_str(passage);
        text.push_str("\n\n");
    }
    if !readable {
        return Err(tl!("No readable document text. Run OCR or turn off Full document to ask about a page image.").into());
    }
    let notice = (missing > 0).then(|| {
        crate::i18n::fmt(
            tl!("Text was missing or incomplete on {missing} of {total} PDF pages."),
            &[("missing", &missing.to_string()), ("total", &source.pages.to_string())],
        )
    });
    Ok(DocumentText { text, notice })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfcraft_engine::Session;

    fn pdf(text: &str) -> ExportSource {
        let mut session = Session::new();
        let bytes = session.create_from_text("Reading test", text).unwrap();
        let id = session.open("reading.pdf", None, bytes, None).unwrap();
        session.get(id).unwrap().export_source()
    }

    #[test]
    fn later_pages_keep_their_pdf_numbers_across_a_missing_text_layer() {
        let extracted = extract(pdf("Hypothesis\u{c}\u{c}Finding")).unwrap();
        assert!(extracted.text.contains("[PDF page 1]\nHypothesis"));
        assert!(extracted.text.contains("[PDF page 2]\n[No readable page text]"));
        assert!(extracted.text.contains("[PDF page 3]\nFinding"));
        assert!(extracted.notice.is_some());
        assert!(extract(pdf("\u{c}")).is_err(), "a document without text cannot be sent as a full-text review");
    }

    #[test]
    fn going_over_budget_refuses_the_whole_request_instead_of_dropping_the_end() {
        let source = pdf("Question\u{c}Answer");
        let complete = extract(source.clone()).unwrap();
        assert!(complete.notice.is_none() && complete.text.contains("Answer"));
        assert!(extract_with_limit(source, complete.text.len() - 1).is_err());
    }
}
