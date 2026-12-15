//! The configured provider's bearer token belongs to one endpoint and one local settings profile.
use std::path::Path;

use zeroize::Zeroizing;

#[cfg(target_os = "macos")]
const SERVICE: &str = "local.pdfcraft.readingassistant.model";
// Security.framework's errSecItemNotFound.
#[cfg(target_os = "macos")]
const ITEM_NOT_FOUND: i32 = -25300;

#[cfg(target_os = "macos")]
fn account(profile: &Path, base_url: &str) -> Result<Option<String>, String> {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use pdfcraft_engine::sign::keys::DigestAlg;

    let endpoint = super::compatible::endpoint(base_url)?;
    let profile = match profile.canonicalize() {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(tl!("The model settings folder is unavailable.").into()),
    };
    let digest = DigestAlg::Sha256.digest(&[profile.as_os_str().as_encoded_bytes(), b"\0", endpoint.as_str().as_bytes()]);
    Ok(Some(URL_SAFE_NO_PAD.encode(digest)))
}

#[cfg(target_os = "macos")]
pub(super) fn load(profile: &Path, base_url: &str) -> Result<Option<Zeroizing<String>>, String> {
    let Some(account) = account(profile, base_url)? else { return Ok(None) };
    let error = || tl!("The Mac Keychain could not read the saved API key.").to_string();
    let bytes = match security_framework::passwords::get_generic_password(SERVICE, &account) {
        Ok(value) => Zeroizing::new(value),
        Err(e) if e.code() == ITEM_NOT_FOUND => return Ok(None),
        Err(_) => return Err(error()),
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| error())?;
    Ok(Some(Zeroizing::new(text.to_owned())))
}

#[cfg(target_os = "macos")]
pub(super) fn store(profile: &Path, base_url: &str, key: &str) -> Result<(), String> {
    let account = account(profile, base_url)?.ok_or_else(|| tl!("The model settings folder is unavailable.").to_owned())?;
    let key = key.trim();
    if key.is_empty() {
        return Err(tl!("The API key has an invalid format.").into());
    }
    security_framework::passwords::set_generic_password(SERVICE, &account, key.as_bytes())
        .map_err(|_| tl!("The Mac Keychain could not save the API key.").into())
}

#[cfg(target_os = "macos")]
pub(super) fn remove(profile: &Path, base_url: &str) -> Result<(), String> {
    let Some(account) = account(profile, base_url)? else { return Ok(()) };
    match security_framework::passwords::delete_generic_password(SERVICE, &account) {
        Err(e) if e.code() != ITEM_NOT_FOUND => Err(tl!("The Mac Keychain could not remove the saved API key.").into()),
        _ => Ok(()),
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn load(_: &Path, _: &str) -> Result<Option<Zeroizing<String>>, String> {
    Ok(None)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn store(_: &Path, _: &str, _: &str) -> Result<(), String> {
    Err(tl!("Secure storage for model API keys is unavailable on this platform.").into())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn remove(_: &Path, _: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn provider_credentials_follow_the_configured_endpoint_and_profile() {
        let profile = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let base = "https://provider.test/tenant/v1";
        let id = account(profile.path(), base).unwrap().unwrap();
        assert_eq!(account(profile.path(), "https://PROVIDER.TEST:443/tenant/v1/chat/completions/").unwrap().as_deref(), Some(id.as_str()));
        assert_ne!(account(profile.path(), "https://provider.test/neighbour/v1").unwrap().unwrap(), id);
        assert_ne!(account(profile.path(), "https://provider.test:8443/tenant/v1").unwrap().unwrap(), id);
        assert_ne!(account(second.path(), base).unwrap().unwrap(), id);
        assert!(account(profile.path(), "https://provider.test/v1?token=secret").is_err());
    }
}
