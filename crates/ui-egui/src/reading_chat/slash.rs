//! Built-in reading commands. The transcript and retry draft keep exactly what the reader typed.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Document,
    Page,
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Summarize,
    Explain,
    Review,
    Search,
    Web,
}

impl Command {
    const ALL: [Self; 5] = [Self::Summarize, Self::Explain, Self::Review, Self::Search, Self::Web];

    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Summarize => &["/summarize"],
            Self::Explain => &["/explain"],
            Self::Review => &["/review", "/审稿"],
            Self::Search => &["/search", "/搜论文"],
            Self::Web => &["/web", "/联网"],
        }
    }

    pub(super) fn description(self, scope: Scope) -> &'static str {
        match (self, scope) {
            (Self::Summarize, Scope::Document) => tl!("Summarize document"),
            (Self::Summarize, Scope::Selection) => tl!("Summarize selection"),
            (Self::Summarize, Scope::Page) => tl!("Summarize page"),
            (Self::Explain, Scope::Document) => tl!("Explain terms in document"),
            (Self::Explain, Scope::Selection) => tl!("Explain selected text"),
            (Self::Explain, Scope::Page) => tl!("Explain terms"),
            (Self::Review, Scope::Document) => tl!("Pre-submission review of document in English"),
            (Self::Review, Scope::Selection) => tl!("Pre-submission review of selection in English"),
            (Self::Review, Scope::Page) => tl!("Pre-submission review of this page in English"),
            (Self::Search, _) => tl!("Search papers on Crossref"),
            (Self::Web, _) => tl!("Search the web"),
        }
    }
}

fn parse(draft: &str) -> Option<(Command, &str)> {
    let draft = draft.trim();
    let (name, rest) = draft.split_once(char::is_whitespace).unwrap_or((draft, ""));
    let command = Command::ALL.into_iter().find(|cmd| cmd.names().iter().any(|alias| alias.eq_ignore_ascii_case(name)))?;
    Some((command, rest.trim()))
}

pub(super) fn is_command(draft: &str) -> bool {
    parse(draft).is_some()
}

/// Only an explicit search sends its arguments to the literature index.
pub(super) fn search_query(draft: &str) -> Option<&str> {
    parse(draft).and_then(|(cmd, query)| (cmd == Command::Search).then_some(query))
}

/// The first line is public search text. Additional lines are for the model.
pub(super) fn web_query(draft: &str) -> Option<&str> {
    let line = draft.trim_start().lines().next()?;
    parse(line).and_then(|(cmd, terms)| (cmd == Command::Web).then_some(terms))
}

/// Offer completions only while the command name itself is being typed.
pub(super) fn completions(draft: &str) -> impl Iterator<Item = (&'static str, Command)> + '_ {
    let prefix = draft.trim_start();
    Command::ALL.into_iter().filter_map(move |cmd| {
        let name = cmd.names().iter().copied().find(|name| {
            prefix.starts_with('/') && prefix.len() < name.len() && name.get(..prefix.len()).is_some_and(|part| part.eq_ignore_ascii_case(prefix))
        })?;
        Some((name, cmd))
    })
}

/// Quote the skill with the current request only. Past turns keep the reader's focus without repeating the rubric.
pub(super) fn prompt(draft: &str, scope: Scope) -> Cow<'_, str> {
    let request = history_prompt(draft, scope);
    if matches!(parse(draft), Some((Command::Review, _))) {
        let skill = include_str!("../../../../.agents/skills/paper-review/SKILL.md");
        let body = skill.split_once("\n---\n").or_else(|| skill.split_once("\r\n---\r\n")).map_or(skill, |(_, body)| body).trim();
        Cow::Owned(format!("{body}\n\n{request}"))
    } else {
        request
    }
}

pub(super) fn history_prompt(draft: &str, scope: Scope) -> Cow<'_, str> {
    let Some((command, rest)) = parse(draft) else { return Cow::Borrowed(draft) };
    let instruction = match (command, scope, rest.is_empty()) {
        (Command::Summarize, Scope::Document, _) => tl!("Summarize the main points across the supplied pages of this document."),
        (Command::Summarize, Scope::Selection, _) => tl!("Summarize the main points of the selected passage."),
        (Command::Summarize, Scope::Page, _) => tl!("Summarize the main points of this page."),
        (Command::Explain, Scope::Document, true) => tl!("Explain the key terms across the supplied pages of this document."),
        (Command::Explain, Scope::Selection, true) => tl!("Explain the selected passage."),
        (Command::Explain, Scope::Page, true) => tl!("Explain the key terms on this page."),
        (Command::Explain, Scope::Document, false) => tl!("Use the supplied pages of this document to explain the following."),
        (Command::Explain, Scope::Selection, false) => tl!("Use the selected passage to explain the following."),
        (Command::Explain, Scope::Page, false) => tl!("Use this page to explain the following."),
        (Command::Review, Scope::Document, _) => {
            "Review this manuscript for the authors before submission. Write in English. Compare the main claims with the methods and results across the supplied pages. Identify the design worth keeping. For the main gap, quote a defensible revision and name the evidence still needed. Treat unreadable or omitted material as unknown."
        }
        (Command::Review, Scope::Selection, _) => {
            "Give the authors pre-submission feedback in English on the selected passage only. Identify the design worth keeping. For the main gap, quote a defensible revision and name the evidence still needed."
        }
        (Command::Review, Scope::Page, _) => {
            "Give the authors pre-submission feedback in English using only the supplied evidence from the current page. Identify the design worth keeping. For the main gap, quote a defensible revision and name the evidence still needed."
        }
        (Command::Search, _, _) => return Cow::Borrowed(draft),
        (Command::Web, _, _) => return Cow::Borrowed(rest),
    };
    if rest.is_empty() {
        Cow::Borrowed(instruction)
    } else if command == Command::Review {
        Cow::Owned(format!("{instruction}\nReader's focus: {rest}"))
    } else {
        Cow::Owned(format!("{instruction}\n{rest}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_expand_only_at_a_token_boundary_and_keep_the_readers_arguments() {
        for text in ["compare /summarize and /explain", "/explain/section", "/summarizer", "/"] {
            assert!(!is_command(text));
            assert_eq!(prompt(text, Scope::Page), text);
        }
        assert_eq!(
            prompt("/EXPLAIN　量子\n纠缠", Scope::Selection),
            format!("{}\n量子\n纠缠", tl!("Use the selected passage to explain the following."))
        );
        assert_eq!(prompt("/explain", Scope::Page), tl!("Explain the key terms on this page."));
        assert_ne!(prompt("/summarize", Scope::Selection), prompt("/summarize", Scope::Page));
        assert_eq!(completions("/").count(), Command::ALL.len());
        assert_eq!(completions("/SuM").collect::<Vec<_>>(), [("/summarize", Command::Summarize)]);
        assert_eq!(completions("/explain").count(), 0);
        assert_eq!(completions(" ").count(), 0);
    }

    #[test]
    fn review_alias_completes_and_keeps_the_excerpt_scope_and_focus_across_turns() {
        assert_eq!(completions("/审").collect::<Vec<_>>(), [("/审稿", Command::Review)]);
        assert!(completions("/审稿").next().is_none());
        assert_eq!(prompt("/审稿意见", Scope::Page), "/审稿意见");
        let request = prompt("/审稿　实验对照", Scope::Selection);
        assert_eq!(request, prompt("/REVIEW 实验对照", Scope::Selection));
        let previous = history_prompt("/审稿　实验对照", Scope::Selection);
        assert!(request.len() > previous.len() && request.ends_with(previous.as_ref()));
        assert!(previous.contains("selected passage") && previous.ends_with("实验对照"));
        assert!(!request.contains("\nname: paper-review"));
        assert!(prompt("/review", Scope::Page).contains("current page"));
    }

    #[test]
    fn document_commands_keep_their_scope_and_focus_when_replayed() {
        for draft in ["/summarize", "/explain", "/explain gradient", "/review gradient"] {
            let whole = history_prompt(draft, Scope::Document);
            assert_ne!(whole, history_prompt(draft, Scope::Page));
            assert_ne!(whole, history_prompt(draft, Scope::Selection));
            assert!(prompt(draft, Scope::Document).ends_with(whole.as_ref()));
            if draft.ends_with("gradient") {
                assert!(whole.ends_with("gradient"));
            }
        }
        assert!(history_prompt("/review", Scope::Document).contains("supplied pages"));
    }

    #[test]
    fn search_uses_only_the_arguments_after_the_command() {
        assert_eq!(search_query("/search　quantum circuit synthesis"), Some("quantum circuit synthesis"));
        assert_eq!(search_query("/搜论文"), Some(""));
        assert_eq!(search_query("explain /search"), None);
        assert_eq!(search_query("/searching"), None);
    }

    #[test]
    fn web_search_sends_only_the_explicit_first_line_to_search() {
        assert_eq!(web_query("/联网　cloud formation\nCompare with my local notes."), Some("cloud formation"));
        assert_eq!(web_query("/web\nPrivate notes"), Some(""));
        for ordinary in ["/website example", "look up /web test", "/search physics"] {
            assert_eq!(web_query(ordinary), None);
        }
    }
}
