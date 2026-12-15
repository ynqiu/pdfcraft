//! Capture the image delivered by the platform to the focused question. Clipboard access
//! finishes with the paste event. Encoding and thumbnail preparation run off the UI thread.
use std::sync::{Arc, mpsc::Receiver};

use craft::ui::runtime::focus;
use egui::{ColorImage, Context, Event, Id, RawInput, Rect, Ui};

use super::{Conversation, DocId, MAX_PASTED_IMAGES, PastedImage, ReadingChat, Reply, Service, background};
use crate::create_ui::{MAX_IMAGE_BYTES, MAX_IMAGE_SIDE, png_from_rgba};

const FIELD_KEY: &str = "reading-chat-image-paste-field";
const THUMB_SIDE: usize = 192;

#[derive(Clone, Copy)]
struct Target {
    doc: DocId,
    service: Service,
    epoch: u64,
}

#[derive(Clone, Copy)]
struct Field {
    target: Target,
    id: Id,
    rect: Rect,
}

pub(super) fn remember_field(ui: &Ui, id: Id, rect: Rect, doc: DocId, service: Service, epoch: u64) {
    if !ui.is_sizing_pass() {
        let field = Field { target: Target { doc, service, epoch }, id, rect: rect.intersect(ui.clip_rect()) };
        ui.data_mut(|d| d.insert_temp(Id::unique(FIELD_KEY), Some(field)));
    }
}

struct Prepared {
    png: Arc<[u8]>,
    size: [usize; 2],
    thumbnail: ColorImage,
}

pub(super) struct Job {
    target: Target,
    pixel_bytes: usize,
    reply: Receiver<Reply<Prepared>>,
}

impl Conversation {
    pub(super) fn preparing_image(&self) -> bool {
        self.preparing_images > 0
    }
}

impl ReadingChat {
    fn image_draft(&mut self, target: Target) -> Option<&mut Conversation> {
        if target.service == Service::Compatible && self.connection_epoch != target.epoch {
            return None;
        }
        self.conversations.get_mut(&(target.doc, target.service))
    }

    /// Before Craft dispatches clipboard input to the text editor or document underneath it.
    pub(crate) fn paste_input(&mut self, ctx: &Context, raw: &mut RawInput, active: Option<DocId>) {
        self.finish_images(ctx);
        // The renderer registers only visible editors. Taking the entry each frame also
        // expires it when the dock closes, a document changes or a different panel renders.
        let field = ctx.data_mut(|d| d.remove_temp::<Option<Field>>(Id::unique(FIELD_KEY))).flatten();
        let Some(field) = field else { return };
        if !raw.focused || active != Some(field.target.doc) || self.service != field.target.service || !focus::is_focused(ctx, field.id) {
            return;
        }
        let mut still_focused = true;
        raw.events.retain(|event| {
            match event {
                Event::PointerButton { pos, pressed: true, .. } if !field.rect.contains(*pos) => still_focused = false,
                Event::WindowFocused(false) | Event::Key { key: egui::Key::Tab | egui::Key::Escape, pressed: true, .. } => still_focused = false,
                Event::PasteImage(pixels) if still_focused => {
                    self.enqueue_image(ctx, field.target, pixels);
                    return false;
                }
                _ => {}
            }
            true
        });
    }

    fn enqueue_image(&mut self, ctx: &Context, target: Target, pixels: &Arc<ColorImage>) {
        let used: usize = self.image_jobs.iter().map(|j| j.pixel_bytes).sum();
        let jobs = self.image_jobs.len();
        let Some(chat) = self.image_draft(target) else { return };
        let enqueue = || -> Reply<Job> {
            if chat.images.len() + chat.preparing_images >= MAX_PASTED_IMAGES {
                return Err(tl!("You can attach up to four screenshots per question.").into());
            }
            let pixel_bytes = checked_bytes(pixels)?;
            if jobs >= MAX_PASTED_IMAGES || used.saturating_add(pixel_bytes) > MAX_IMAGE_BYTES {
                return Err(tl!("Wait for the other screenshots to finish preparing, then paste again.").into());
            }
            let image = Arc::clone(pixels);
            Ok(Job { target, pixel_bytes, reply: background(ctx, move || prepare(&image))? })
        };
        match enqueue() {
            Ok(job) => {
                chat.preparing_images += 1;
                self.image_jobs.push_back(job);
            }
            Err(error) => chat.error = Some(error),
        }
    }

    fn finish_images(&mut self, ctx: &Context) {
        // Apply in paste order even if the smaller of two screenshots finishes first.
        while let Some(job) = self.image_jobs.front() {
            let result = match job.reply.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(tl!("The screenshot could not be prepared. Paste it again.").into()),
            };
            let target = job.target;
            self.image_jobs.pop_front();
            let Some(chat) = self.image_draft(target) else { continue };
            chat.preparing_images = chat.preparing_images.saturating_sub(1);
            let outcome = result.and_then(|image| {
                let preview = ctx.load_texture("reading-chat-screenshot", image.thumbnail, egui::TextureOptions::LINEAR);
                chat.add_pasted_image(PastedImage { png: image.png, size: image.size, preview })
            });
            if let Err(error) = outcome {
                chat.error = Some(error);
            }
        }
    }
}

fn checked_bytes(image: &ColorImage) -> Reply<usize> {
    let [w, h] = image.size;
    let count = w.checked_mul(h);
    let bytes = count.and_then(|n| n.checked_mul(4));
    if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE || count != Some(image.pixels.len()) {
        return Err(tl!("The pasted screenshot has invalid dimensions.").into());
    }
    bytes.filter(|n| *n <= MAX_IMAGE_BYTES).ok_or_else(super::request_images::too_large)
}

fn prepare(image: &ColorImage) -> Reply<Prepared> {
    let [width, height] = image.size;
    let longest = width.max(height);
    let bound = longest.min(THUMB_SIDE);
    let size = [(width * bound / longest).max(1), (height * bound / longest).max(1)];
    let mut thumbnail = Vec::with_capacity(size[0] * size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            thumbnail.push(image[(x * width / size[0], y * height / size[1])]);
        }
    }
    let rgba = image.pixels.iter().flat_map(egui::Color32::to_srgba_unmultiplied).collect::<Vec<_>>();
    let png = png_from_rgba(width, height, rgba)?;
    super::request_images::validate(&[&png])?;
    Ok(Prepared { png: png.into(), size: image.size, thumbnail: ColorImage::new(size, thumbnail) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_translucent_paste_keeps_its_original_pixels_and_has_a_small_preview() {
        let red = egui::Color32::from_rgba_unmultiplied(255, 0, 0, 128);
        let mut input = ColorImage::filled([900, 450], red);
        input[(899, 449)] = egui::Color32::BLUE;
        assert!(checked_bytes(&input).is_ok());
        let result = prepare(&input).unwrap();
        assert_eq!(result.size, [900, 450]);
        assert!(result.thumbnail.size[0] < input.size[0]);
        assert_eq!(result.thumbnail.size[0], 2 * result.thumbnail.size[1]);
        let decoded = craft_image_codecs::decode(&result.png).unwrap();
        assert_eq!([decoded.width(), decoded.height()], [900, 450]);
        assert_eq!(&decoded.data()[..4], &[255, 0, 0, 128]);
        assert_eq!(&decoded.data()[decoded.data().len() - 4..], &[0, 0, 255, 255]);
        input.size = [usize::MAX, 20];
        assert!(checked_bytes(&input).is_err());
        input.size = [1, 1];
        assert!(checked_bytes(&input).is_err());
    }

    #[test]
    fn finished_pastes_belong_to_the_original_draft_and_discard_replaced_connections() {
        let ctx = Context::default();
        let mut chat = ReadingChat::default();
        let doc = DocId(7);
        let local = Target { doc, service: Service::Local, epoch: 0 };
        let remote = Target { doc, service: Service::Compatible, epoch: 0 };
        for target in [local, remote] {
            chat.conversations.entry((doc, target.service)).or_default().preparing_images = 1;
            let (tx, rx) = mpsc::channel();
            let image = ColorImage::filled([2, 1], egui::Color32::BLUE);
            tx.send(prepare(&image)).unwrap();
            chat.image_jobs.push_back(Job { target, pixel_bytes: 8, reply: rx });
        }
        chat.service = Service::Compatible;
        chat.connection_epoch = 1;
        chat.conversations.insert((doc, Service::Compatible), Conversation::default());
        chat.finish_images(&ctx);
        let old = &chat.conversations[&(doc, Service::Local)];
        assert_eq!(old.images.len(), 1);
        assert!(!old.preparing_image());
        let replacement = &chat.conversations[&(doc, Service::Compatible)];
        assert!(replacement.images.is_empty() && !replacement.preparing_image());
    }
}
