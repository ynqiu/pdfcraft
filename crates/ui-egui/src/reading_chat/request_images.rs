//! Bound the current question's encoded PNG attachments before constructing provider requests.
use base64::Engine as _;

pub(super) const MAX_IMAGES: usize = 5; // Four pasted screenshots and the optional page.
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn too_large() -> String {
    tl!("The attached images are too large. Remove an image or paste a smaller screenshot, then send again.").to_owned()
}

pub(super) fn validate(images: &[&[u8]]) -> Result<(), String> {
    if images.len() > MAX_IMAGES {
        return Err(tl!("A question can include four screenshots and one PDF page image.").into());
    }
    if images.iter().any(|image| image.is_empty()) {
        return Err(tl!("An attached image is empty. Remove it and paste the screenshot again.").into());
    }
    if images.iter().fold(0usize, |size, image| size.saturating_add(image.len())) > MAX_BYTES {
        return Err(too_large());
    }
    Ok(())
}

/// Leave room for the caller's message text and bind each encoding only to the latest user message.
pub(super) fn base64(images: &[&[u8]], budget: usize) -> Result<Vec<String>, String> {
    validate(images)?;
    let size = images.iter().map(|image| image.len().div_ceil(3) * 4).sum::<usize>();
    if size > budget {
        return Err(too_large());
    }
    Ok(images.iter().map(|image| base64::engine::general_purpose::STANDARD.encode(image)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_small_images_can_exceed_the_shared_budget_after_base64() {
        assert!(base64(&[b"a"], 4).is_ok());
        assert!(base64(&[b"a", b"b"], 4).is_err());
        assert!(validate(&[b"x".as_slice(); MAX_IMAGES + 1]).is_err());
        assert!(validate(&[b""]).is_err());
    }
}
