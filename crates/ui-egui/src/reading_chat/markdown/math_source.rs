//! Protect TeX from Markdown's backslash escapes, emphasis, and table separators.
//! These substitutions exist only for the display parse. The stored answer stays original.
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use craft_flow::{FBlock, Inline, Kind};

pub(super) struct Prepared<'a> {
    pub(super) markdown: String,
    marker: String,
    formulas: Vec<Formula<'a>>,
}

struct Formula<'a> {
    original: &'a str,
    tex: String,
    display: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Delimiter {
    Paren,
    Bracket,
    Dollar,
    DoubleDollar,
}

impl Delimiter {
    fn len(self) -> usize {
        if self == Self::Dollar { 1 } else { 2 }
    }

    fn display(self) -> bool {
        matches!(self, Self::Bracket | Self::DoubleDollar)
    }
}

fn marker(source: &str) -> String {
    const PREFIX: &str = "PdfCraftEquation";
    if !source.contains(PREFIX) {
        return PREFIX.into();
    }
    // A model may quote an earlier token or repeat its prefix many times. Pick a
    // missing numeric suffix in one pass, keeping every replacement short.
    let used: HashSet<usize> = source
        .match_indices(PREFIX)
        .filter_map(|(at, _)| {
            let tail = &source[at + PREFIX.len()..];
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            tail[..digits].parse().ok()
        })
        .collect();
    let mut next = 0;
    while used.contains(&next) {
        next += 1;
    }
    format!("{PREFIX}{next}Q")
}

// Leave both ends of a Markdown link/image to the importer, including escaped
// punctuation in its label and targets with balanced parentheses or TeX-like text.
fn links(line: &str) -> HashMap<usize, usize> {
    if !line.contains("](") && !line.contains("][") && !line.contains("![") {
        return HashMap::new();
    }
    let bytes = line.as_bytes();
    let (mut square, mut round) = (vec![], vec![]);
    let mut pairs = HashMap::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => square.push(i),
            b'(' => round.push(i),
            b']' | b')' => {
                let stack = if bytes[i] == b']' { &mut square } else { &mut round };
                if let Some(start) = stack.pop() {
                    pairs.insert(start, i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    pairs
        .iter()
        .filter_map(|(&start, &end)| {
            if bytes[start] != b'[' {
                return None;
            }
            let last = pairs.get(&(end + 1)).copied().or_else(|| (start > 0 && bytes[start - 1] == b'!').then_some(end))?;
            Some((start, last + 1))
        })
        .collect()
}

pub(super) fn prepare(source: &str) -> Option<Prepared<'_>> {
    if !source.contains('$') && !source.contains(r"\(") && !source.contains(r"\[") {
        return None;
    }
    // Use an alphanumeric marker so adjacent Markdown emphasis keeps its ordinary word
    // boundaries. Identical tokens in a reference label and its definition must match.
    let marker = marker(source);
    let mut prepared = Prepared { markdown: String::new(), marker, formulas: vec![] };
    let mut ids = HashMap::new();
    let mut copied = 0;
    let mut offset = 0;
    let mut open: Option<(Delimiter, usize, usize)> = None;
    let mut fence = None;
    for line in source.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let content = line.trim_start_matches([' ', '\t', '>']);
        let depth = line[..line.len() - content.len()].bytes().filter(|&b| b == b'>').count();
        let content = content.strip_prefix("- ").or_else(|| content.strip_prefix("* ")).unwrap_or(content).trim_start();
        let fence_char = content.as_bytes().first().copied().filter(|c| matches!(c, b'`' | b'~'));
        let run = fence_char.map_or(0, |c| content.bytes().take_while(|b| *b == c).count());
        if let Some((ch, length)) = fence {
            if Some(ch) == fence_char && run >= length && content[run..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if run >= 3 {
            fence = fence_char.map(|ch| (ch, run));
            open = None;
            continue;
        }
        if content.trim().is_empty() || open.is_some_and(|(kind, _, _)| !kind.display()) {
            open = None;
        }
        let protected = links(line);
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'['
                && let Some(&end) = protected.get(&i)
            {
                open = None;
                i = end;
                continue;
            }
            let at = start + i;
            let (kind, can_open, can_close) = match b[i] {
                b'\\' => {
                    let next = b.get(i + 1).copied();
                    i += 1 + usize::from(next.is_some_and(|c| c.is_ascii_punctuation()));
                    match next {
                        Some(b'(') => (Delimiter::Paren, true, false),
                        Some(b')') => (Delimiter::Paren, false, true),
                        Some(b'[') => (Delimiter::Bracket, true, false),
                        Some(b']') => (Delimiter::Bracket, false, true),
                        _ => continue,
                    }
                }
                b'$' => {
                    let n = b[i..].iter().take_while(|c| **c == b'$').count();
                    i += n;
                    if n == 2 {
                        (Delimiter::DoubleDollar, true, true)
                    } else if n == 1 {
                        let before = source[..at].chars().next_back();
                        let after = source[at + 1..].chars().next();
                        let left = after.is_some_and(|c| !c.is_whitespace());
                        let right = before.is_some_and(|c| !c.is_whitespace()) && !after.is_some_and(|c| c.is_ascii_digit());
                        (Delimiter::Dollar, left, right)
                    } else {
                        continue;
                    }
                }
                b'`' => {
                    // Never match an opener in prose with a closer on the other side of a
                    // code delimiter. Complete pairs *inside* spans are restored literally.
                    open = None;
                    i += b[i..].iter().take_while(|c| **c == b'`').count();
                    continue;
                }
                _ => {
                    i += 1;
                    continue;
                }
            };
            if let Some((old, begin, quote_depth)) = open
                && old == kind
                && can_close
            {
                open = None;
                let original = &source[begin..start + i];
                let body = &source[begin + kind.len()..at];
                if body.trim().is_empty() {
                    continue;
                }
                let id = *ids.entry((original, quote_depth)).or_insert_with(|| {
                    let id = prepared.formulas.len();
                    let tex = if quote_depth == 0 {
                        body.trim().to_owned()
                    } else {
                        let mut lines = body.lines();
                        let mut text = lines.next().unwrap_or_default().to_owned();
                        for line in lines {
                            let mut rest = line;
                            for _ in 0..quote_depth {
                                let Some(inner) = rest.trim_start().strip_prefix('>') else { break };
                                rest = inner.strip_prefix(' ').unwrap_or(inner);
                            }
                            text.push('\n');
                            text.push_str(rest);
                        }
                        text.trim().to_owned()
                    };
                    prepared.formulas.push(Formula { original, tex, display: kind.display() });
                    id
                });
                prepared.markdown.push_str(&source[copied..begin]);
                let _ = write!(prepared.markdown, "{}{id}Z", prepared.marker);
                copied = start + i;
            } else if can_open && !open.is_some_and(|(other, _, _)| other.display() && other != kind) {
                open = Some((kind, at, depth));
            }
        }
    }
    if prepared.formulas.is_empty() {
        return None;
    }
    prepared.markdown.push_str(&source[copied..]);
    Some(prepared)
}

impl Prepared<'_> {
    fn pieces(&self, text: &str, mut emit: impl FnMut(&str, Option<&Formula<'_>>)) {
        let mut start = 0;
        for (at, _) in text.match_indices(&self.marker) {
            let tail = &text[at + self.marker.len()..];
            let n = tail.bytes().take_while(u8::is_ascii_digit).count();
            if !tail[n..].starts_with('Z') {
                continue;
            }
            let Some(formula) = tail[..n].parse::<usize>().ok().and_then(|id| self.formulas.get(id)) else {
                continue;
            };
            if at > start {
                emit(&text[start..at], None);
            }
            emit(formula.original, Some(formula));
            start = at + self.marker.len() + n + 1;
        }
        if start < text.len() {
            emit(&text[start..], None);
        }
    }

    fn literal(&self, text: &str) -> String {
        let mut output = String::new();
        self.pieces(text, |s, _| output.push_str(s));
        output
    }

    pub(super) fn restore(&self, blocks: &mut [FBlock]) {
        for b in blocks {
            match b {
                FBlock::Table(t) => {
                    for cell in t.rows.iter_mut().flatten() {
                        self.restore(&mut cell.blocks);
                    }
                }
                FBlock::Para(p) => {
                    let mut restored = vec![];
                    for inline in std::mem::take(&mut p.inlines) {
                        match inline {
                            Inline::Text(text, mut fmt) => {
                                if let Some(target) = &fmt.link
                                    && target.contains(&self.marker)
                                {
                                    fmt.link = Some(self.literal(target).into());
                                }
                                if !text.contains(&self.marker) {
                                    restored.push(Inline::Text(text, fmt));
                                } else if fmt.code || p.kind == Kind::Code || fmt.link.is_some() {
                                    restored.push(Inline::Text(self.literal(&text), fmt));
                                } else {
                                    self.pieces(&text, |part, formula| {
                                        restored.push(match formula {
                                            Some(f) => Inline::Equation { linear: f.tex.clone(), display: f.display },
                                            None => Inline::Text(part.to_owned(), fmt.clone()),
                                        })
                                    });
                                }
                            }
                            Inline::Image(mut img) if img.alt.contains(&self.marker) => {
                                img.alt = self.literal(&img.alt);
                                restored.push(Inline::Image(img));
                            }
                            other => restored.push(other),
                        }
                    }
                    p.inlines = restored;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> Vec<FBlock> {
        let prepared = prepare(source);
        let mut flow = craft_markdown::parse(prepared.as_ref().map_or(source, |p| p.markdown.as_str()));
        if let Some(p) = prepared {
            p.restore(&mut flow.blocks);
        }
        flow.blocks
    }

    fn equations(blocks: &[FBlock]) -> Vec<(&str, bool)> {
        let mut found = vec![];
        for b in blocks {
            match b {
                FBlock::Para(p) => found.extend(p.inlines.iter().filter_map(|i| match i {
                    Inline::Equation { linear, display } => Some((linear.as_str(), *display)),
                    _ => None,
                })),
                FBlock::Table(t) => {
                    for cell in t.rows.iter().flatten() {
                        found.extend(equations(&cell.blocks));
                    }
                }
            }
        }
        found
    }

    #[test]
    fn tex_survives_markdown_inside_chinese_lists_headings_quotes_and_tables() {
        let source = r"# 概率 \(a_j=1-(1-q)^j\)

- **从 $10^{-4}\to10^{-2}$ 增加**，随后见下式。

> \[
> E=1-\tfrac{1}{n^2}\mathrm{Tr}\!\left[U^\dagger U\right].
> \]

| 解释 | 公式 |
| --- | --- |
| 结果 | $$g=\text{成功}\mid x$$ |";
        let blocks = parse(source);
        assert_eq!(
            equations(&blocks),
            [
                (r"a_j=1-(1-q)^j", false),
                (r"10^{-4}\to10^{-2}", false),
                (r"E=1-\tfrac{1}{n^2}\mathrm{Tr}\!\left[U^\dagger U\right].", true),
                (r"g=\text{成功}\mid x", true),
            ]
        );
        let FBlock::Para(list) = &blocks[1] else {
            panic!("list");
        };
        assert!(list.list.is_some());
        assert!(list.inlines.iter().any(|i| matches!(i, Inline::Text(t,f) if f.bold && t.contains("从"))));
        assert!(list.inlines.iter().any(|i| matches!(i, Inline::Text(t,f) if f.bold && t.contains("增加"))));
    }

    #[test]
    fn literal_code_escaped_delimiters_prices_and_links_keep_their_original_content() {
        let literal = r"Prices are $5.00 or $10, and \$x\$ stays literal. \\(escaped\\) stays literal too.

`$x$ \(n\)` and ``sample ` $$plain$$``

~~~tex
\[x_1\]  $5 and $10
~~~

[read $docs$](https://example.org/price/$kind$) or ![chart $plain$](https://example.org/$figure$.png).";
        let control = craft_markdown::parse(literal);
        let mut blocks = parse(&format!("{literal}\n\n真正的公式 $x_1$."));
        assert_eq!(equations(&blocks), [("x_1", false)]);
        blocks.pop();
        assert_eq!(blocks, control.blocks);
    }
}
