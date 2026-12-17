//! Display-only paper and ink. The worker maps the finished page, so scanned pages, vector
//! drawings and annotations use the same palette as the paper underneath them.

use egui::{Color32, ColorImage};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct ReadingPalette {
    pub(super) paper: Color32,
    ink: Color32,
    dark: bool,
}

impl ReadingPalette {
    pub(crate) fn for_appearance(appearance: crate::ReadingAppearance, warmth: u8) -> Option<Self> {
        let dark = match appearance {
            crate::ReadingAppearance::Dark => true,
            crate::ReadingAppearance::Warm if warmth > 0 => false,
            _ => return None,
        };
        // These are paper and ink, independent of interface colours. Dark paper starts at
        // charcoal; the light palette starts at the original white paper and black ink.
        let amount = f32::from(warmth.min(crate::MAX_READING_WARMTH)) / f32::from(crate::MAX_READING_WARMTH);
        let (paper, ink) = if dark {
            (
                Color32::from_rgb(38, 38, 42).lerp_to_gamma(Color32::from_rgb(48, 36, 25), amount),
                Color32::from_rgb(236, 236, 239).lerp_to_gamma(Color32::from_rgb(244, 210, 159), amount),
            )
        } else {
            (
                Color32::WHITE.lerp_to_gamma(Color32::from_rgb(246, 217, 152), amount),
                Color32::BLACK.lerp_to_gamma(Color32::from_rgb(52, 38, 24), amount),
            )
        };
        Some(Self { paper, ink, dark })
    }

    pub(super) fn apply(self, mut image: ColorImage) -> ColorImage {
        // The darkest and lightest channels become the two endpoints. In dark mode, invert
        // HSL lightness while retaining hue and chroma: c' = c + 255 - (max + min).
        let (lo, hi) = if self.dark { (self.paper, self.ink) } else { (self.ink, self.paper) };
        let lo = lo.to_array();
        let hi = hi.to_array();
        let ramp: [[u8; 3]; 256] =
            std::array::from_fn(|i| std::array::from_fn(|ch| ((usize::from(lo[ch]) * (255 - i) + usize::from(hi[ch]) * i + 127) / 255) as u8));
        for pixel in &mut image.pixels {
            let [r, g, b, a] = pixel.to_array();
            if a == 0 {
                continue;
            }
            let [r, g, b, _] = if a == 255 { [r, g, b, a] } else { pixel.to_srgba_unmultiplied() };
            let offset = if self.dark { 255 - i16::from(r.max(g).max(b)) - i16::from(r.min(g).min(b)) } else { 0 };
            let map = |c: u8, ch: usize| ramp[(i16::from(c) + offset) as usize][ch];
            *pixel = Color32::from_rgba_unmultiplied(map(r, 0), map(g, 1), map(b, 2), a);
        }
        image
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::pictures::{DocPages, PrintPage};
    use craft::ui::primitives::textures::{LoadedPicture, ThumbRender, ThumbRequest, ThumbSource};

    fn image(job: ThumbRender) -> ColorImage {
        let ThumbRender::Later(job) = job else { panic!("expected a page job") };
        let LoadedPicture::Image(image) = job(&craft::host::queue::Cancel::new()).unwrap() else { panic!("expected an image") };
        image
    }

    #[test]
    fn warmer_paper_preserves_translucent_ink() {
        for appearance in [crate::ReadingAppearance::Dark, crate::ReadingAppearance::Warm] {
            let cool = ReadingPalette::for_appearance(appearance, 1).unwrap();
            let warm = ReadingPalette::for_appearance(appearance, crate::MAX_READING_WARMTH).unwrap();
            let amber = |c: Color32| i16::from(c.r()) - i16::from(c.b());
            assert!(amber(warm.paper) > amber(cool.paper));
            let red = Color32::from_rgba_unmultiplied(255, 0, 0, 128);
            let paint = warm.apply(ColorImage::new([3, 1], vec![Color32::RED, red, Color32::TRANSPARENT]));
            let opaque = paint.pixels[0];
            assert_eq!(paint.pixels[1], Color32::from_rgba_unmultiplied(opaque.r(), opaque.g(), opaque.b(), red.a()));
            assert_eq!(paint.pixels[2], Color32::TRANSPARENT);
        }
    }

    #[test]
    fn reading_palette_colours_scanned_pages_and_detail_without_tinting_prints() {
        let mut session = pdfcraft_engine::Session::new();
        let rgb: Vec<u8> = [255, 255, 255, 0, 0, 0, 220, 20, 20, 20, 20, 220].repeat(8);
        let scan = craft_image_codecs::Image::from_u8(4, 8, craft_image_codecs::ChannelLayout::Rgb, rgb).unwrap();
        let png = craft_image_codecs::encode(&scan, craft_image_codecs::Format::Png, &Default::default()).unwrap();
        let bytes = session.create_from_images(&[("first.png".into(), png.clone()), ("second.png".into(), png)]).unwrap();
        let doc = session.open_new("scan.pdf", bytes).unwrap();
        let original = DocPages::new(&session, doc);
        let full = ThumbRequest::for_cell(96.0, 1.0);
        let detail = full.region(egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.5)));
        for appearance in [crate::ReadingAppearance::Dark, crate::ReadingAppearance::Warm] {
            let palette = ReadingPalette::for_appearance(appearance, 3).unwrap();
            let tinted = DocPages::new(&session, doc).reading_palette(Some(palette));
            for page in 0usize..2 {
                for req in [&full, &detail] {
                    assert_ne!(original.revision(&page, req), tinted.revision(&page, req));
                    let out = image(tinted.render(&page, req));
                    assert!(out.pixels.contains(&tinted.paper()) && out.pixels.contains(&palette.ink));
                    assert!(out.pixels.iter().any(|p| i16::from(p.r()) - i16::from(p.b()) > 70), "a red stripe remains red");
                    assert!(out.pixels.iter().any(|p| i16::from(p.b()) - i16::from(p.r()) > 70), "a blue stripe remains blue");
                }
                let print = PrintPage { page, grayscale: false };
                assert_eq!(original.revision(&print, &full), tinted.revision(&print, &full));
                assert_eq!(image(original.render(&print, &full)), image(tinted.render(&print, &full)));
            }
        }
    }
}
