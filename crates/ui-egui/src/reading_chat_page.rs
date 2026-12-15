//! Capture the displayed document revision before rendering a page for the reading assistant.

use crate::PdfCraftApp;
use pdfcraft_engine::export::Exporter;

type RenderPage = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;

pub(super) fn snapshot(app: &PdfCraftApp, page: usize) -> Result<RenderPage, String> {
    let doc = app.active_ids().and_then(|(_, id)| app.session.get(id)).ok_or_else(|| tl!("Open a document first").to_string())?;
    if !doc.allows_copying() {
        return Err(crate::copy_refused().to_string());
    }
    let size = doc.info.pages.get(page).ok_or_else(|| tl!("Page not found").to_string())?;
    let long_edge = f64::from(size.width.max(size.height));
    // Exporter supports at least 18 dpi. Refuse oversized sheets instead of allocating a very large image.
    let dpi = (72.0 * 1600.0 / long_edge).min(144.0);
    if !dpi.is_finite() || dpi < 18.0 {
        return Err(tl!("This page is too large to send as an image.").to_string());
    }
    let source = doc.export_source();
    Ok(Box::new(move || Exporter::from_source(source).png(page, dpi)))
}
