//! Typeset a parsed equation on native text baselines. A linear reading of each line
//! also participates in the transcript's normal text selection and accessibility.
use std::sync::Arc;

use craft_math::math::{self, FracKind, MClass, MNode, MRun, MScr, MSty, ScriptKind};
use egui::cache::{ComputerMut, FrameCache};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, Pos2, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

#[derive(Default)]
struct Parse;

struct Equation {
    nodes: Vec<MNode>,
    cached: egui::epaint::mutex::Mutex<Option<(LayoutKey, Arc<Layout>)>>,
}

impl ComputerMut<&str, Arc<Equation>> for Parse {
    fn compute(&mut self, tex: &str) -> Arc<Equation> {
        Arc::new(Equation {
            nodes: if tex.len() > 20_000 && tex.chars().nth(20_000).is_some() { Vec::new() } else { parse(tex) },
            cached: Default::default(),
        })
    }
}

// TeX's legacy roman declaration applies to the remainder of its group. The
// importer treats it as a one-argument command unless the group is made explicit.
fn parse(tex: &str) -> Vec<MNode> {
    let mut rest = tex;
    let mut normalized = String::new();
    while let Some((prefix, suffix)) = rest.split_once(r"{\rm") {
        normalized.push_str(prefix);
        if suffix.starts_with(char::is_whitespace) {
            normalized.push_str(r"\mathrm{");
            rest = suffix.trim_start();
        } else {
            normalized.push_str(r"{\rm");
            rest = suffix;
        }
    }
    let source = if normalized.is_empty() {
        tex
    } else {
        normalized.push_str(rest);
        normalized.as_str()
    };
    semantic_alphabets(craft_math::math_latex::parse_latex(source))
}

// The reading and paint paths share the actual Unicode letter. This also lets
// the on-demand font provider discover the math glyph from the visible shape.
fn semantic_alphabets(nodes: Vec<MNode>) -> Vec<MNode> {
    nodes
        .into_iter()
        .map(|node| match node {
            MNode::Run(mut run) => {
                if run.scr != MScr::Roman {
                    let bold = matches!(run.sty, Some(MSty::Bold | MSty::BoldItalic));
                    let italic = matches!(run.sty, Some(MSty::Italic | MSty::BoldItalic));
                    run.text = run.text.chars().map(|c| math::math_alnum(c, bold, italic, run.scr)).collect();
                }
                MNode::Run(run)
            }
            other => craft_math::math_linear::map_args(other, &semantic_alphabets),
        })
        .collect()
}

#[derive(PartialEq)]
struct LayoutKey {
    width: f32,
    size: f32,
    ink: Color32,
    scale: f32,
    fonts: egui::epaint::text::FontCacheRevision,
    language: Option<String>,
}

// Coordinates are relative to the baseline. Above and below include all children.
#[derive(Default)]
struct MathBox {
    width: f32,
    above: f32,
    below: f32,
    paint: Vec<(Vec2, Mark)>,
}

enum Mark {
    Text(Arc<Galley>),
    Rule { width: f32, weight: f32 },
}

impl MathBox {
    fn place(&mut self, other: Self, x: f32, y: f32) {
        self.width = self.width.max(x + other.width);
        self.above = self.above.max(other.above - y);
        self.below = self.below.max(other.below + y);
        self.paint.extend(other.paint.into_iter().map(|(pos, mark)| (pos + vec2(x, y), mark)));
    }

    fn append(&mut self, other: Self) {
        self.place(other, self.width, 0.);
    }

    fn rule(&mut self, x: f32, y: f32, width: f32, weight: f32) {
        self.paint.push((vec2(x, y), Mark::Rule { width, weight }));
    }

    fn height(&self) -> f32 {
        self.above + self.below
    }
}

struct Line {
    content: MathBox,
    selection: Arc<Galley>,
}

struct Layout {
    lines: Vec<Line>,
    size: Vec2,
}

struct Typesetter<'a> {
    ui: &'a Ui,
    ink: Color32,
}

impl Typesetter<'_> {
    fn text(&self, text: &str, size: f32, italic: bool, bold: bool, alphabet: MScr) -> MathBox {
        let font = if alphabet == MScr::Monospace {
            FontId::monospace(size)
        } else if bold {
            FontId::new(size, egui::FontFamily::Name(craft::ui::fonts::SEMIBOLD.into()))
        } else {
            FontId::proportional(size)
        };
        let format = TextFormat { font_id: font, italics: italic && alphabet == MScr::Roman, color: self.ink, ..Default::default() };
        let galley = self.ui.painter().layout_job(LayoutJob::single_section(text.to_owned(), format));
        let above = galley.rows.first().and_then(|r| r.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(size * 0.8);
        MathBox { width: galley.size().x, above, below: galley.size().y - above, paint: vec![(vec2(0., -above), Mark::Text(galley))] }
    }

    // The parser merges adjacent characters in one run. Keep words and numbers
    // together but allow a long equation to wrap at its operators and punctuation.
    fn runs(&self, run: &MRun, size: f32, mut add: impl FnMut(MathBox, String)) {
        let mut at = 0;
        while at < run.text.len() {
            let rest = &run.text[at..];
            let mut chars = rest.char_indices();
            let Some((_, first)) = chars.next() else { break };
            let class = math::math_class(first);
            let variable = |c: char| c.is_ascii_alphabetic() || ('α'..='ω').contains(&c) || ('Α'..='Ω').contains(&c);
            let stop = if class == MClass::Ord && !first.is_whitespace() {
                chars
                    .find(|(_, c)| c.is_whitespace() || math::math_class(*c) != MClass::Ord || variable(*c) != variable(first))
                    .map_or(rest.len(), |(i, _)| i)
            } else {
                first.len_utf8()
            };
            let raw = &rest[..stop];
            let italic = matches!(run.sty, Some(MSty::Italic | MSty::BoldItalic)) || (run.sty.is_none() && !run.nor && variable(first));
            let bold = matches!(run.sty, Some(MSty::Bold | MSty::BoldItalic));
            let glyphs = if raw == "-" && !run.nor && !run.lit { "−" } else { raw };
            let mut item = self.text(glyphs, size, italic, bold, run.scr);
            if !run.lit && !run.nor && matches!(class, MClass::Rel | MClass::Bin) {
                let gap = size * if class == MClass::Rel { 0.15 } else { 0.09 };
                let mut spaced = MathBox::default();
                spaced.place(item, gap, 0.);
                spaced.width += gap;
                item = spaced;
            }
            add(item, raw.to_owned());
            at += stop;
        }
    }

    fn sequence(&self, nodes: &[MNode], size: f32) -> MathBox {
        let mut out = MathBox::default();
        for node in nodes {
            if let MNode::Run(run) = node {
                self.runs(run, size, |part, _| out.append(part));
            } else {
                out.append(self.node(node, size));
            }
        }
        out
    }

    fn scripts(&self, mut base: MathBox, sub: &[MNode], sup: &[MNode], size: f32, before: bool) -> MathBox {
        let small = (size * 0.73).max(6.);
        let sub = self.sequence(sub, small);
        let sup = self.sequence(sup, small);
        let prefix = if before { sub.width.max(sup.width) } else { 0. };
        let x = if before { 0. } else { base.width };
        let up = -(base.above * 0.6).max(sup.below + size * 0.28);
        let down = (base.below + size * 0.22).max(sub.above - size * 0.24);
        let mut out = MathBox::default();
        if prefix > 0. {
            out.place(base, prefix, 0.);
            base = out;
        }
        if sup.width > 0. {
            base.place(sup, x, up);
        }
        if sub.width > 0. {
            base.place(sub, x, down);
        }
        base
    }

    fn node(&self, node: &MNode, size: f32) -> MathBox {
        match node {
            MNode::Frac { kind: FracKind::Bar | FracKind::NoBar, num, den } => {
                let small = (size * 0.87).max(6.);
                let top = self.sequence(num, small);
                let bottom = self.sequence(den, small);
                let width = top.width.max(bottom.width) + size * 0.32;
                let axis = -size * 0.26;
                let gap = size * 0.12;
                let mut out = MathBox { width, ..Default::default() };
                let (x, y) = ((width - top.width) * 0.5, axis - gap - top.below);
                out.place(top, x, y);
                let (x, y) = ((width - bottom.width) * 0.5, axis + gap + bottom.above);
                out.place(bottom, x, y);
                if matches!(node, MNode::Frac { kind: FracKind::Bar, .. }) {
                    out.rule(0., axis, width, (size * 0.065).max(0.7));
                }
                out
            }
            MNode::Script { kind, base, sub, sup } => self.scripts(self.sequence(base, size), sub, sup, size, *kind == ScriptKind::Pre),
            MNode::Nary { chr, sub, sup, e, .. } => {
                let symbol = self.text(&chr.to_string(), size * 1.2, false, false, MScr::Roman);
                let mut out = self.scripts(symbol, sub, sup, size, false);
                out.append(self.sequence(e, size));
                out
            }
            MNode::Func { name, e } => {
                let mut out = self.sequence(name, size);
                out.width += size * 0.1;
                out.append(self.sequence(e, size));
                out
            }
            MNode::Delim { beg, end, sep, elems, .. } => {
                let mut out = MathBox::default();
                let delim = |c: char| self.text(&c.to_string(), size, false, false, MScr::Roman);
                if let Some(c) = beg {
                    out.append(delim(*c));
                }
                for (i, arg) in elems.iter().enumerate() {
                    if i > 0
                        && let Some(c) = sep
                    {
                        out.append(delim(*c));
                    }
                    out.append(self.sequence(arg, size));
                }
                if let Some(c) = end {
                    out.append(delim(*c));
                }
                out
            }
            MNode::Rad { deg, deg_hide, e } => {
                let body = self.sequence(e, size);
                let mut out = MathBox::default();
                if !deg_hide && !deg.is_empty() {
                    out.place(self.sequence(deg, (size * 0.65).max(6.)), 0., -size * 0.5);
                }
                out.append(self.text("√", size.max(body.height() * 0.9), false, false, MScr::Roman));
                let x = out.width;
                let top = -body.above - size * 0.06;
                out.rule(x, top, body.width, (size * 0.065).max(0.7));
                out.above = out.above.max(-top + 1.);
                out.append(body);
                out
            }
            MNode::Bar { top, e } => {
                let mut out = self.sequence(e, size);
                let y = if *top {
                    out.above += 2.;
                    -out.above + 1.
                } else {
                    out.below += 2.;
                    out.below - 1.
                };
                out.rule(0., y, out.width, 1.);
                out
            }
            // Keep less common structures legible in the shared UnicodeMath notation.
            _ => self.text(&math::to_linear(std::slice::from_ref(node)), size, false, false, MScr::Roman),
        }
    }

    fn layout(&self, nodes: &[MNode], size: f32, width: f32) -> Layout {
        let mut rows = Vec::new();
        let mut row = MathBox::default();
        let mut reading = String::new();
        let mut push = |part: MathBox, text: String| {
            if row.width > 0. && row.width + part.width > width {
                rows.push((std::mem::take(&mut row), std::mem::take(&mut reading)));
            }
            row.append(part);
            reading.push_str(&text);
        };
        for node in nodes {
            if let MNode::Run(run) = node {
                self.runs(run, size, &mut push);
            } else {
                push(self.node(node, size), math::to_linear(std::slice::from_ref(node)));
            }
        }
        if !reading.is_empty() {
            rows.push((row, reading));
        }

        let mut extent = Vec2::ZERO;
        let lines = rows
            .into_iter()
            .map(|(content, reading)| {
                // Use one linear selection hit-map per visual line, including its fraction
                // slash and script markers. The positioned math ink is painted separately.
                let font = FontId::proportional(size);
                let natural = self.ui.painter().layout_no_wrap(reading.clone(), font.clone(), self.ink).size().x;
                let font = FontId { size: (size * content.width / natural.max(1.)).clamp(1., size * 2.), ..font };
                let style = TextFormat { font_id: font, line_height: Some(content.height()), color: Color32::TRANSPARENT, ..Default::default() };
                let selection = self.ui.painter().layout_job(LayoutJob::single_section(reading, style));
                extent.x = extent.x.max(content.width);
                extent.y += content.height();
                Line { content, selection }
            })
            .collect();
        Layout { lines, size: extent }
    }
}

impl Layout {
    fn show(&self, ui: &mut Ui, display: bool, width: f32) -> Response {
        let ink = ui.visuals().text_color();
        let box_width = if display { width.max(self.size.x) } else { self.size.x };
        let (rect, response) = ui.allocate_exact_size(vec2(box_width, self.size.y), Sense::hover());
        let has_selection = ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
        let mut y = rect.top();
        for (index, line) in self.lines.iter().enumerate() {
            let size = vec2(line.content.width, line.content.height());
            let x = if display { rect.center().x - size.x / 2. } else { rect.left() };
            let top = pos2(x, y);
            let hit = ui.interact(Rect::from_min_size(top, size), response.id.with(index), Sense::click_and_drag());
            hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), line.selection.text()));
            if ui.is_rect_visible(hit.rect) || (ui.is_visible() && has_selection) {
                egui::text_selection::LabelSelectionState::label_text_selection(ui, &hit, top, Arc::clone(&line.selection), ink, egui::Stroke::NONE);
                #[cfg(target_os = "macos")]
                if hit.dragged_by(egui::PointerButton::Primary) {
                    crate::app::note_text_drag(ui.ctx());
                }
            }
            if ui.is_rect_visible(hit.rect) {
                let baseline = Pos2::new(x, y + line.content.above);
                for (offset, mark) in &line.content.paint {
                    let pos = baseline + *offset;
                    match mark {
                        Mark::Text(galley) => ui.painter().galley(pos, Arc::clone(galley), ink),
                        Mark::Rule { width, weight } => {
                            ui.painter().hline(pos.x..=pos.x + width, pos.y, (*weight, ink));
                        }
                    }
                }
            }
            y += size.y;
        }
        response
    }
}

pub(super) fn show(ui: &mut Ui, tex: &str, display: bool, font_size: f32) -> Response {
    let equation = ui.memory_mut(|m| Arc::clone(m.caches.cache::<FrameCache<Arc<Equation>, Parse>>().get(tex)));
    // Retain the entire source if it exceeded the parser’s input limit.
    if equation.nodes.is_empty() {
        return super::selectable_label(ui, egui::Label::new(tex).wrap());
    }
    let width = ui.max_rect().width().max(1.);
    let key = LayoutKey {
        width,
        size: font_size,
        ink: ui.visuals().text_color(),
        scale: ui.pixels_per_point(),
        fonts: ui.fonts_mut(|f| f.cache_revision_and_mark_used()),
        language: ui.language(),
    };
    let mut cached = equation.cached.lock();
    let layout = if let Some((previous, layout)) = &*cached
        && *previous == key
    {
        Arc::clone(layout)
    } else {
        let layout = Arc::new(Typesetter { ui, ink: key.ink }.layout(&equation.nodes, font_size, width));
        *cached = Some((key, Arc::clone(&layout)));
        layout
    };
    drop(cached);
    if layout.size.x > width + 0.5 {
        // A single indivisible structure, such as a wide denominator, can exceed a
        // whole line. Keep the original type size and make its full width reachable.
        egui::ScrollArea::horizontal()
            .id_salt(ui.next_auto_id())
            .max_width(width)
            .auto_shrink([false, true])
            .show(ui, |ui| layout.show(ui, display, width))
            .inner
    } else {
        layout.show(ui, display, width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripts_and_fraction_occupy_distinct_vertical_positions() {
        let ctx = craft::ui::testing::Frames::new().ctx;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let layout = Typesetter { ui, ink: Color32::BLACK }.layout(&craft_math::math_latex::parse_latex(r"I_{k}^{2}=\frac{a}{b}"), 16., 600.);
            let content = &layout.lines[0].content;
            let glyph_y = |needle| {
                content
                    .paint
                    .iter()
                    .find_map(|(p, m)| match m {
                        Mark::Text(g) if g.text() == needle => Some(p.y + g.rows[0].glyphs[0].pos.y),
                        _ => None,
                    })
                    .unwrap()
            };
            assert!(glyph_y("2") < glyph_y("I") && glyph_y("k") > glyph_y("I"));
            let axis = content.paint.iter().find_map(|(p, m)| matches!(m, Mark::Rule { .. }).then_some(p.y)).unwrap();
            assert!(glyph_y("a") < axis && axis < glyph_y("b"));
            assert!(layout.lines[0].selection.text().contains('/') && layout.lines[0].selection.text().contains('^'));
        });
        out.textures_delta.clear();
    }
    #[test]
    fn explicit_alphabets_reach_the_font_provider_and_roman_groups_keep_their_style() {
        let nodes = parse(r"\mathcal E+\mathbb S_{\rm noisy}");
        let runs = match nodes.last().unwrap() {
            MNode::Script { sub, .. } => sub,
            other => panic!("expected a subscript, got {other:?}"),
        };
        assert!(matches!(runs.as_slice(), [MNode::Run(r)] if r.text == "noisy" && r.sty == Some(MSty::Plain)));
        assert!(math::to_linear(&nodes).contains('ℰ') && math::to_linear(&nodes).contains('𝕊'));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let content = Typesetter { ui, ink: Color32::BLACK }.sequence(&nodes, 16.);
            let painted: String = content.paint.iter().filter_map(|(_, m)| if let Mark::Text(g) = m { Some(g.text()) } else { None }).collect();
            assert!(painted.contains('ℰ') && painted.contains('𝕊'));
        });
        out.textures_delta.clear();
    }

    #[test]
    fn wrapped_math_keeps_relations_and_the_last_operand() {
        let ctx = craft::ui::testing::Frames::new().ctx;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let typesetter = Typesetter { ui, ink: Color32::BLACK };
            let nodes = craft_math::math_latex::parse_latex(r"p_1\approx p_2\to p_3+\text{final}");
            let wide = typesetter.layout(&nodes, 16., 600.);
            let narrow = typesetter.layout(&nodes, 16., 70.);
            assert!(wide.lines.len() < narrow.lines.len());
            let read = |v: &Layout| v.lines.iter().map(|l| l.selection.text()).collect::<String>();
            assert_eq!(read(&wide), read(&narrow));
            assert!(read(&narrow).contains('≈') && read(&narrow).ends_with("final"));
        });
        out.textures_delta.clear();
    }
}
