//! Build identities shared by the desktop build script and its regression tests.

pub fn ai_release_version<'a>(version: &'a str, base: &str, nightly: bool, profile: &str) -> Result<&'a str, &'static str> {
    if nightly {
        return Err("PDFCRAFT_AI_RELEASE requires a stable build channel");
    }
    if profile != "release" {
        return Err("build AI release packages with cargo build --release");
    }
    let serial = version.strip_prefix(base).and_then(|suffix| suffix.strip_prefix("-ai."));
    if serial.is_some_and(|n| !n.is_empty() && (n == "0" || !n.starts_with('0')) && n.bytes().all(|b| b.is_ascii_digit())) {
        Ok(version)
    } else {
        Err("PDFCRAFT_AI_RELEASE must match the workspace version followed by -ai.N")
    }
}

pub fn is_nightly_version(version: &str) -> bool {
    let Some((base, suffix)) = version.split_once("-nightly.") else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let base: Vec<_> = base.split('.').collect();
    let parts: Vec<_> = suffix.split('.').collect();
    base.len() == 3
        && base.iter().all(|s| digits(s))
        && parts.len() == 4
        && parts[0].len() == 8
        && digits(parts[0])
        && digits(parts[1])
        && digits(parts[2])
        && parts[3].strip_prefix('g').is_some_and(|sha| sha.len() == 12 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

pub fn windows_icon_path(nightly: bool) -> &'static str {
    if nightly { "../../assets/app-icon/pdfcraft-nightly.ico" } else { "../../assets/app-icon/pdfcraft.ico" }
}

#[cfg(test)]
mod tests {
    use super::{ai_release_version, is_nightly_version, windows_icon_path};

    #[test]
    fn ai_package_identity_is_bound_to_its_base_version_channel_and_profile() {
        let release = "1.2.3-ai.12";
        assert_eq!(ai_release_version(release, "1.2.3", false, "release"), Ok(release));
        assert!(ai_release_version(release, "1.2.3", false, "debug").is_err());
        assert!(ai_release_version(release, "1.2.3", true, "release").is_err());
        for invalid in ["1.2.30-ai.12", "1.2.3", "1.2.3-ai.", "1.2.3-ai.01", "1.2.3-ai.1\ncargo:rustc-cfg=x"] {
            assert!(ai_release_version(invalid, "1.2.3", false, "release").is_err());
        }
    }

    #[test]
    fn windows_resource_uses_the_flavor_specific_icon_without_changing_stable() {
        assert_eq!(windows_icon_path(false), "../../assets/app-icon/pdfcraft.ico");
        assert_eq!(windows_icon_path(true), "../../assets/app-icon/pdfcraft-nightly.ico");
    }

    #[test]
    fn explicit_feed_identity_is_required_for_a_nightly_build() {
        assert!(is_nightly_version("0.22.0-nightly.20261129.17.1.gabcdef012345"));
        for invalid in [
            "",
            "0.22.0",
            "0.22.0-nightly",
            "0.22.0-nightly.20261129",
            "0.22.0-nightly.20261129.17.1.gABCDEF012345",
            "0.22.0-nightly.20261129.17.1.gabcdef012345\n",
        ] {
            assert!(!is_nightly_version(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn version_cannot_inject_a_path_or_an_extra_build_directive() {
        for invalid in [
            "../0.22.0-nightly.20261129.1.1.gabcdef012345",
            "0.22.0-nightly.20261129.1.1.gabcdef012345/other",
            "0.22.0-nightly.20261129.1.1.gabcdef012345\ncargo:rustc-cfg=other",
        ] {
            assert!(!is_nightly_version(invalid));
        }
    }
}
