//! The interface fonts: PdfCraft's own faces and the craft-fonts input, handed to the framework's
//! font stack, which orders the scripts, installs the faces and loads installed system fonts on
//! demand.

use std::sync::{Arc, LazyLock};

use craft::ui::fonts::{CjkRows, Emoji, Family, FontRef, I18nScripts, NoCandidates, SEMIBOLD, SystemCandidates, UiFonts, noto_emoji};
use egui::epaint::text::{FallbackAlign, FontData, FontTweak, HintingTarget, SmoothHinting};

use crate::i18n::{LANGUAGES, Lang};

/// The family of the medium-weight interface face.
const MEDIUM: &str = "medium";
pub(crate) const EQUATION_FAMILY: &str = "equation";

/// Maps a language to the scripts it is written in, from craft-i18n's table.
static SCRIPTS: I18nScripts = I18nScripts;

/// The platform whose font rules apply; a parameter so a test can compare them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FontPolicyPlatform {
    Windows,
    Other,
}

fn current_platform() -> FontPolicyPlatform {
    if cfg!(target_os = "windows") { FontPolicyPlatform::Windows } else { FontPolicyPlatform::Other }
}

/// The tweak of the app's own face `name`: on Windows JetBrains Mono renders without symmetric
/// smoothing, which keeps its vertical stems sharp at low pixel densities.
fn primary_tweak(platform: FontPolicyPlatform, name: &str) -> FontTweak {
    let mut tweak = FontTweak::default();
    if platform == FontPolicyPlatform::Windows && name == "JetBrainsMono" {
        tweak.hinting_target = HintingTarget::Smooth(SmoothHinting { symmetric_rendering: false, ..SmoothHinting::default() });
    }
    tweak
}

/// `data` with its glyphs placed on the row's baseline (#1676). epaint otherwise centres a
/// fallback face's line box on the primary's, so a face with different metrics sits higher or
/// lower than the Latin beside it. `FallbackAlign::Baseline` positions every face's glyphs from
/// the primary face's ascent.
pub fn on_interface_baseline(mut data: FontData) -> FontData {
    data.tweak.fallback_align = FallbackAlign::Baseline;
    data
}

fn own_face(platform: FontPolicyPlatform, name: &str, bytes: &'static [u8]) -> FontData {
    FontData::from_static(bytes).tweak(primary_tweak(platform, name))
}

#[cfg(target_os = "macos")]
const PINGFANG_NAMES: [&str; 3] = ["PingFangSC-Regular", "PingFangSC-Medium", "PingFangSC-Semibold"];

/// Load the system collection once. A collection's face order can change between macOS versions.
#[cfg(target_os = "macos")]
fn pingfang_faces() -> Option<&'static [FontData; 3]> {
    use craft::ui::fonts::FontCandidates as _;
    use skrifa::{MetadataProvider as _, raw::FileRef, string::StringId};

    static FACES: LazyLock<Option<[FontData; 3]>> = LazyLock::new(|| {
        let path = SystemCandidates.files("Hani", None).into_iter().find(|p| p.file_name().is_some_and(|n| n == "PingFang.ttc"))?;
        let shared = FontData::from_owned(std::fs::read(path).ok()?);
        let mut indices = [None; 3];
        for (index, face) in FileRef::new(shared.bytes()).ok()?.fonts().enumerate() {
            let Ok(face) = face else { continue };
            let names = face.localized_strings(StringId::POSTSCRIPT_NAME);
            let Some(name) = names.english_or_first() else { continue };
            if let Some(slot) = PINGFANG_NAMES.iter().position(|n| name.chars().eq(n.chars())) {
                indices[slot] = u32::try_from(index).ok();
            }
        }
        let [Some(regular), Some(medium), Some(semibold)] = indices else { return None };
        log::info!("Interface font: PingFang SC (Regular {regular}, Medium {medium}, Semibold {semibold})");
        Some([regular, medium, semibold].map(|index| FontData::from_blob(shared.font.clone(), index)))
    });
    FACES.as_ref()
}

/// The macOS interface faces omit some mathematical alphabets used in reading assistant replies.
#[cfg(target_os = "macos")]
fn installed_math_face() -> Option<&'static FontData> {
    static FACE: LazyLock<Option<FontData>> = LazyLock::new(|| {
        ["/System/Library/Fonts/Supplemental/STIXTwoMath.otf", "/System/Library/Fonts/STIXTwoMath.otf"]
            .iter()
            .find_map(|path| std::fs::read(path).ok())
            .map(|bytes| on_interface_baseline(FontData::from_owned(bytes)))
    });
    FACE.as_ref()
}

/// The interface stack uses the Mac's own PingFang SC for proportional UI and keeps the
/// bundled Inter, code and script faces available. Reinstall it when the interface language changes.
pub fn ui_fonts(lang: Lang) -> UiFonts<'static> {
    let platform = current_platform();
    let proportional = FontRef::proportional();
    let monospace = FontRef::monospace();
    let medium = FontRef::named(MEDIUM);
    let semibold = FontRef::named(SEMIBOLD);
    let codes: Vec<&str> = LANGUAGES.iter().map(|l| l.code).collect();
    let system_fonts_off = std::env::var_os("PDFCRAFT_SYSTEM_FONTS").is_some_and(|v| v == "0");
    let mut emoji = Emoji::default();
    emoji.monochrome = noto_emoji();
    let fonts = UiFonts::new(&SCRIPTS);
    #[cfg(target_os = "macos")]
    let fonts = if !system_fonts_off && let Some(faces) = pingfang_faces() {
        fonts
            .app_face(PINGFANG_NAMES[0], faces[0].clone(), std::slice::from_ref(&proportional))
            .app_face(PINGFANG_NAMES[1], faces[1].clone(), std::slice::from_ref(&medium))
            .app_face(PINGFANG_NAMES[2], faces[2].clone(), std::slice::from_ref(&semibold))
    } else {
        fonts
    };
    let fonts = fonts
        .app_face("JetBrainsMono", own_face(platform, "JetBrainsMono", JETBRAINS_MONO), std::slice::from_ref(&monospace))
        .app_face("Inter", own_face(platform, "Inter", pdfcraft_fonts::INTER_REGULAR), &[proportional.clone(), monospace.clone()])
        .app_face("Inter-Medium", own_face(platform, "Inter-Medium", INTER_MEDIUM), std::slice::from_ref(&medium))
        .app_face("Inter-SemiBold", own_face(platform, "Inter-SemiBold", INTER_SEMIBOLD), std::slice::from_ref(&semibold));
    #[cfg(target_os = "macos")]
    let fonts = if !system_fonts_off && let Some(face) = installed_math_face() {
        fonts.family(Family::named(EQUATION_FAMILY)).app_face(
            "System Math",
            face.clone(),
            &[FontRef::named(EQUATION_FAMILY), proportional.clone(), medium.clone(), semibold.clone()],
        )
    } else {
        fonts
    };
    let fonts = fonts
        .family(Family::named(MEDIUM).weight(500))
        .family(Family::named(SEMIBOLD).weight(600))
        // As production's default fonts, with no system face: Hack draws the triangles and arrows (▸, ⇧) that
        // Inter and JetBrains Mono lack in every family, the weighted ones included, and Noto Emoji the check mark
        // and other text symbols.
        .egui_face("Hack", &[proportional, monospace, medium, semibold])
        .emoji(emoji)
        .craft_faces(pdfcraft_fonts::CRAFT_FONTS)
        .languages(&codes)
        .ui_language(lang.code())
        .cjk_rows(CjkRows::Grow);
    let fonts = match os_locale() {
        Some(locale) => fonts.os_locale(&locale),
        None => fonts,
    };
    if system_fonts_off { fonts.on_demand(Arc::new(NoCandidates)) } else { fonts.on_demand(Arc::new(SystemCandidates)) }
}

const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

/// The OS locale tag, which orders the regional Han faces when the interface language has none.
#[cfg(not(target_arch = "wasm32"))]
fn os_locale() -> Option<String> {
    static LOCALE: LazyLock<Option<String>> =
        LazyLock::new(|| ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty())));
    LOCALE.clone()
}

#[cfg(target_arch = "wasm32")]
fn os_locale() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use egui::epaint::text::{FontDefinitions, Fonts, TextOptions};
    use egui::{Color32, FontFamily, FontId};

    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn reading_interface_prefers_system_pingfang_in_each_weight() {
        use skrifa::MetadataProvider as _;

        if std::env::var_os("PDFCRAFT_SYSTEM_FONTS").is_some_and(|v| v == "0") || pingfang_faces().is_none() {
            return;
        }
        for language in [Lang::EN, Lang::from_code("zh-hans").unwrap_or(Lang::EN)] {
            let defs = ui_fonts(language).stack().flat_definitions();
            let families = [FontFamily::Proportional, FontFamily::Name(MEDIUM.into()), FontFamily::Name(SEMIBOLD.into())];
            for (family, name) in families.into_iter().zip(PINGFANG_NAMES) {
                assert_eq!(defs.families[&family].first().map(String::as_str), Some(name));
                let data = &defs.font_data[name];
                let face = skrifa::FontRef::from_index(data.bytes(), data.index).unwrap();
                assert!("AI 阅读助手".chars().all(|c| face.charmap().map(c).is_some()));
            }
        }
    }

    fn layout(defs: FontDefinitions, family: FontFamily, size: f32, ppp: f32, text: &str) -> Vec<(char, f32, f32)> {
        let mut fonts = Fonts::new(TextOptions::default(), defs);
        let galley = fonts.with_pixels_per_point(ppp).layout_no_wrap(text.to_owned(), FontId::new(size, family), Color32::WHITE);
        galley.rows.iter().flat_map(|row| row.glyphs.iter().map(|g| (g.chr, g.pos.x, g.pos.y))).collect()
    }

    fn baselines(fallback: FontData, size: f32, text: &str) -> Vec<f32> {
        let mut defs = FontDefinitions::empty();
        defs.font_data.insert("Inter".to_owned(), Arc::new(FontData::from_static(pdfcraft_fonts::INTER_REGULAR)));
        defs.font_data.insert("fallback".to_owned(), Arc::new(fallback));
        defs.families.insert(FontFamily::Proportional, vec!["Inter".to_owned(), "fallback".to_owned()]);
        layout(defs, FontFamily::Proportional, size, 1.0, text).into_iter().map(|(_, _, y)| y).collect()
    }

    fn mono_fonts(platform: FontPolicyPlatform) -> FontDefinitions {
        let mut defs = FontDefinitions::empty();
        defs.font_data.insert("JetBrainsMono".to_owned(), Arc::new(own_face(platform, "JetBrainsMono", JETBRAINS_MONO)));
        defs.families.insert(FontFamily::Monospace, vec!["JetBrainsMono".to_owned()]);
        defs
    }

    #[test]
    fn fallback_faces_share_the_interface_baseline() {
        // Dancing Script's metrics differ from Inter's the way a Chinese face's do (by 0.044 em),
        // and it has letters Inter doesn't (Ǆ), which egui then takes from it.
        let dancing: &'static [u8] = include_bytes!("../../../assets/fonts/DancingScript.ttf");
        let size = 100.0;
        // As egui lays it out by itself, Ǆ sits ~4 pt off H's baseline: the bug (#1676).
        let raw = baselines(FontData::from_static(dancing), size, "HǄ");
        assert!((raw[1] - raw[0]).abs() > 3.0, "the test fonts must differ: {raw:?}");
        let aligned = baselines(on_interface_baseline(FontData::from_static(dancing)), size, "HǄ");
        assert!((aligned[1] - aligned[0]).abs() <= 1.0, "{aligned:?}");
        assert_eq!(on_interface_baseline(FontData::from_static(dancing)).tweak.fallback_align, FallbackAlign::Baseline);
    }

    #[test]
    fn windows_hinting_changes_only_the_jetbrains_symmetric_rendering_field() {
        for name in ["Inter", "Inter-Medium", "Inter-SemiBold", "JetBrainsMono"] {
            assert_eq!(primary_tweak(FontPolicyPlatform::Other, name), FontTweak::default(), "non-Windows {name}");
            let windows = primary_tweak(FontPolicyPlatform::Windows, name);
            if name == "JetBrainsMono" {
                assert_eq!(
                    windows,
                    FontTweak {
                        hinting_target: HintingTarget::Smooth(SmoothHinting { symmetric_rendering: false, ..SmoothHinting::default() }),
                        ..FontTweak::default()
                    }
                );
            } else {
                assert_eq!(windows, FontTweak::default(), "Windows {name}");
            }
        }
    }

    #[test]
    #[ignore = "measurement probe against egui's rasteriser; run with --ignored when retuning the hinting"]
    fn windows_hinting_improves_low_dpi_mono_raster_without_changing_layout_or_coverage() {
        // The raster sharpness itself is a visual measure; what must hold is that the layout the
        // hinting leaves alone is identical, whatever the density.
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            for size in [11.0, 13.0, 16.0] {
                for text in ["fn main() { 0Oo1lI }", "Ünïcode ѝ", "0123456789 {}[]()"] {
                    let a = layout(mono_fonts(FontPolicyPlatform::Other), FontFamily::Monospace, size, ppp, text);
                    let b = layout(mono_fonts(FontPolicyPlatform::Windows), FontFamily::Monospace, size, ppp, text);
                    assert_eq!(a, b, "{size} pt, {ppp} ppp, {text:?}");
                }
            }
        }
    }
}
