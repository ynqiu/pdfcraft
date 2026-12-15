//! The opt-in is per PDF and per local Zotero database. Only an "Always Allow" key goes
//! into the Mac's Keychain; neither the key nor the opt-in is part of a shared transcript.
use std::fs;
use std::io::ErrorKind;

use super::archive::Archive;
use super::zotero_client::Zotero;

#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "local.pdfcraft.readingassistant.zotero";

const MARKER: &str = "zotero-enabled";

pub(super) fn restore(archive: &Archive, client: &mut Zotero) -> bool {
    if fs::read_to_string(archive.directory().join(MARKER)).ok().as_deref() != Some(client.server_id()) {
        return false;
    }
    #[cfg(target_os = "macos")]
    if let Ok(bytes) = security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, client.server_id())
        && let Ok(key) = String::from_utf8(bytes)
    {
        client.use_remembered_key(zeroize::Zeroizing::new(key));
        return client.remembered_key().is_some();
    }
    false
}

pub(super) fn remember(archive: &Archive, client: &Zotero) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(key) = client.remembered_key() {
        security_framework::passwords::set_generic_password(KEYCHAIN_SERVICE, client.server_id(), key.as_bytes())
            .map_err(|_| tl!("Sync is on for this session. The Mac Keychain could not save the authorization.").to_owned())?;
        archive
            .ensure_directory()
            .and_then(|()| craft::atomic::atomic_write(&archive.directory().join(MARKER), client.server_id().as_bytes()))
            .map_err(|_| tl!("Sync is on for this session. The setting for this PDF could not be saved.").to_owned())?;
    } else {
        // A new, one-time grant must not revive an earlier persistent opt-in on restart.
        pause(archive)?;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (archive, client);
    Ok(())
}

pub(super) fn pause(archive: &Archive) -> Result<(), String> {
    match fs::remove_file(archive.directory().join(MARKER)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(tl!("The sync setting for this PDF could not be removed.").to_owned()),
        _ => Ok(()),
    }
}
