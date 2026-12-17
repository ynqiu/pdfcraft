//! The SVG icon catalog the build embeds, the app icon sets registered beside it, and their rasteriser.

use craft_svg::tree::draw::{self as svg_draw, tiny_skia};
use egui::{Color32, ColorImage};
use std::sync::{PoisonError, RwLock};

use super::svg_tree;

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// An app's own icon set: SVG documents drawn beside the built-in catalog in every `IconSet`.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct AppIcons {
    /// The set's name, for the log line that refuses a clashing registration.
    pub name: &'static str,
    /// The documents' own stroke width, `None` when they are drawn as drawn.
    pub stroke_width: Option<f32>,
    /// Each icon's name and SVG document.
    pub icons: &'static [(&'static str, &'static [u8])],
}

impl AppIcons {
    /// The set `name` of `icons`, each an icon name and its SVG document, drawn with `stroke_width` when it is `Some`.
    pub const fn new(name: &'static str, stroke_width: Option<f32>, icons: &'static [(&'static str, &'static [u8])]) -> Self {
        Self { name, stroke_width, icons }
    }
}

/// Registers `set` in the process-wide list beside the built-in catalog; runs before the first pass.
///
/// Registering the same set again is a no-op; a name the built-in catalog or an earlier app set has is refused with a
/// log line.
pub fn register_app_icons(set: &'static AppIcons) {
    let mut guard = APPS.write().unwrap_or_else(PoisonError::into_inner);
    let registry = &mut *guard;
    if registry.sets.iter().any(|known| std::ptr::eq(*known, set)) {
        return;
    }
    let set_at = registry.sets.len();
    registry.sets.push(set);
    for (icon, (name, _)) in set.icons.iter().enumerate() {
        if find(name).is_some() {
            log::warn!("app icon set {:?}: icon {name:?} is refused, the built-in catalog has it", set.name);
            continue;
        }
        match registry.index.binary_search_by(|(known, ..)| (*known).cmp(name)) {
            Ok(at) => {
                let earlier = registry.sets[registry.index[at].1].name;
                log::warn!("app icon set {:?}: icon {name:?} is refused, set {earlier:?} has it", set.name);
            }
            Err(at) => registry.index.insert(at, (name, set_at, icon)),
        }
    }
}

/// The registered sets and the sorted index of their icons: name, set, position in the set.
struct Registry {
    sets: Vec<&'static AppIcons>,
    index: Vec<(&'static str, usize, usize)>,
}

/// Process-wide like the generated catalog: it is the icon catalog, not pass state.
static APPS: RwLock<Registry> = RwLock::new(Registry { sets: Vec::new(), index: Vec::new() });

/// An icon the lookup found: a catalog position or an app set's icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Entry {
    /// The position in the built-in catalog.
    Catalog(usize),
    /// The icon `icon` of the registered set `set`.
    App { set: usize, icon: usize },
}

/// The icon called `name`: the built-in catalog first, then the registered app sets.
pub(crate) fn lookup(name: &str) -> Option<Entry> {
    if let Some(index) = find(name) {
        return Some(Entry::Catalog(index));
    }
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let at = registry.index.binary_search_by(|(known, ..)| (*known).cmp(name)).ok()?;
    let (_, set, icon) = registry.index[at];
    Some(Entry::App { set, icon })
}

/// The name, document and own stroke width of an app icon.
fn app_icon(set: usize, icon: usize) -> (&'static str, &'static [u8], Option<f32>) {
    let registry = APPS.read().unwrap_or_else(PoisonError::into_inner);
    let set = registry.sets[set];
    let (name, svg) = set.icons[icon];
    (name, svg, set.stroke_width)
}

/// The position of the icon called `name` in the catalog.
pub(crate) fn find(name: &str) -> Option<usize> {
    NAMES.binary_search(&name).ok()
}

/// Every icon name, sorted.
pub(crate) fn names() -> &'static [&'static str] {
    &NAMES
}

/// Whether `entry` flips under right-to-left; no app icon does.
pub(crate) fn directional(entry: Entry) -> bool {
    match entry {
        Entry::Catalog(index) => DIRECTIONAL[index],
        Entry::App { .. } => false,
    }
}

/// The document's own stroke width of `entry` in `set`, `None` for a document drawn with fills or as drawn.
pub(crate) fn entry_stroke_width(entry: Entry, set: IconSet) -> Option<f32> {
    match entry {
        Entry::Catalog(index) => stroke_width(index, set),
        Entry::App { set: s, icon } => app_icon(s, icon).2,
    }
}

/// One class set of an icon's drawing. An app icon's parts marked `class="accent"` read in the accent ink and those
/// marked `class="fixed"` keep their own colours; every other part reads in the icon's ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Layer {
    /// The parts outside both classes, in white.
    Ink,
    /// The `accent` parts, in white.
    Accent,
    /// The `fixed` parts in their own colours.
    Fixed,
    /// The `fixed` parts in white, for an icon that paints every layer in one ink (disabled).
    FixedMask,
}

impl Layer {
    /// The style sheet that hides every part outside the layer; the SVG engine applies it, so the class is matched
    /// by its own selectors.
    fn style_sheet(self) -> &'static str {
        match self {
            Layer::Ink => ".accent, .accent *, .fixed, .fixed * { visibility: hidden }",
            Layer::Accent => "* { visibility: hidden } .accent, .accent * { visibility: visible }",
            Layer::Fixed | Layer::FixedMask => "* { visibility: hidden } .fixed, .fixed * { visibility: visible }",
        }
    }
}

/// Stroke request carried in the texture key. Calibrated icons use a physical width and custom
/// drawings without a calibrated stroke retain their authored proportions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RasterStroke {
    Pixels64(u32),
    AuthoredPercent(u32),
}

/// The `layer` of `entry` at `px` x `px` physical pixels, in white or, for [`Layer::Fixed`], as drawn. A catalog entry
/// has only an ink layer, drawn as [`rasterise`]; its other layers are transparent. An app entry is drawn with its
/// set's stroke width, the layer's parts only.
pub(crate) fn rasterise_entry(entry: Entry, set: IconSet, px: u32, stroke: RasterStroke, mirrored: bool, layer: Layer) -> ColorImage {
    let (width_px, authored_scale) = match stroke {
        RasterStroke::Pixels64(px64) => (px64 as f32 / 64.0, 1.0),
        RasterStroke::AuthoredPercent(percent) => (0.0, percent as f32 / 100.0),
    };
    match (entry, layer) {
        (Entry::Catalog(index), Layer::Ink) => rasterise(index, set, px, width_px, mirrored),
        (Entry::Catalog(_), _) => ColorImage::filled([px as usize; 2], Color32::TRANSPARENT),
        (Entry::App { set: s, icon }, layer) => {
            let (name, svg, own) = app_icon(s, icon);
            let drawn = draw(svg, Some(layer.style_sheet()), own, px, width_px, authored_scale, mirrored);
            image(drawn, px, layer == Layer::Fixed, || format!("app icon {name}"))
        }
    }
}

/// The image of a drawn pixmap, in white with the drawing's alpha or, when `as_drawn`, in its own colours; a failed
/// drawing gives a transparent image and a log line.
fn image(drawn: Result<tiny_skia::Pixmap, String>, px: u32, as_drawn: bool, label: impl FnOnce() -> String) -> ColorImage {
    let size = [px as usize; 2];
    match drawn {
        // Both tiny-skia's pixels and egui's colours are premultiplied.
        Ok(pixmap) if as_drawn => {
            ColorImage::new(size, pixmap.pixels().iter().map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha())).collect())
        }
        Ok(pixmap) => ColorImage::new(size, pixmap.pixels().iter().map(|p| Color32::from_white_alpha(p.alpha())).collect()),
        Err(error) => {
            log::error!("{}: {error}", label());
            ColorImage::filled(size, Color32::TRANSPARENT)
        }
    }
}

/// The icon in white at `px` x `px` physical pixels, its alpha from the drawing; tinted when drawn.
///
/// A document drawn with strokes is drawn `stroke_px` physical pixels wide, one drawn with fills as drawn. `mirrored`
/// flips the drawing horizontally. A document that fails to parse gives a transparent image and a log line.
pub(crate) fn rasterise(index: usize, set: IconSet, px: u32, stroke_px: f32, mirrored: bool) -> ColorImage {
    let drawn = draw(svg(index, set), None, stroke_width(index, set), px, stroke_px, 1.0, mirrored);
    image(drawn, px, false, || format!("icon {} in {}", NAMES[index], set.id()))
}

/// `svg` under `style_sheet` (one class set, see [`Layer`]); `own` is the document's own stroke width in view-box
/// units. A document without one uses the requested scale of its authored stroke widths.
fn draw(
    svg: &[u8],
    style_sheet: Option<&str>,
    own: Option<f32>,
    px: u32,
    stroke_px: f32,
    authored_scale: f32,
    mirrored: bool,
) -> Result<tiny_skia::Pixmap, String> {
    let mut tree = svg_tree::parse_styled(svg, style_sheet)?;
    let view = tree.size();
    let factor = own.map_or(authored_scale, |own| stroke_px * view.width() / (px as f32 * own));
    if factor != 1.0 {
        // Every stroke scales by the same factor, retaining the drawing's thinner details and fills.
        let text = std::str::from_utf8(svg).map_err(|e| e.to_string())?;
        tree = svg_tree::parse_styled(scale_stroke_widths(text, factor).as_bytes(), style_sheet)?;
    }
    let (sx, sy) = (px as f32 / view.width(), px as f32 / view.height());
    let transform =
        if mirrored { tiny_skia::Transform::from_row(-sx, 0.0, 0.0, sy, px as f32, 0.0) } else { tiny_skia::Transform::from_scale(sx, sy) };
    svg_draw::render(&tree, transform, px, px, 0, ICON_DRAW_BUDGET).map_err(|refusal| refusal.message)
}

/// Bytes drawing one icon may allocate, its target included.
const ICON_DRAW_BUDGET: u64 = 64 << 20;

/// `svg` with each `stroke-width="..."` attribute multiplied by `factor`.
fn scale_stroke_widths(svg: &str, factor: f32) -> String {
    const ATTR: &str = "stroke-width=\"";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find(ATTR) {
        let value_start = start + ATTR.len();
        out.push_str(&rest[..value_start]);
        rest = &rest[value_start..];
        let end = rest.find('"').unwrap_or(rest.len());
        match rest[..end].parse::<f32>() {
            Ok(width) => out.push_str(&format!("{:.3}", width * factor)),
            Err(_) => out.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
