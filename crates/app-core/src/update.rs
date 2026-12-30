//! Update-flow constants and URL building (ported from `ui/splash.rs`).
//!
//! The check/download/install *side effects* stay in the shells (a
//! phone updates through its store, not a zip) — but which endpoint to
//! ask and how versions compare is shared knowledge.

/// Remote endpoint that returns just the latest version string. It stays
/// that: every installed copy since 1.0 reads the whole answer as the
/// version.
pub const VERSION_URL: &str = "https://baucord.com/version";

/// Base URL for downloads — append the platform-specific filename.
pub(crate) const DOWNLOAD_BASE: &str = "https://baucord.com";

/// Platform-specific zip filename suffix.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub const PLATFORM_SUFFIX: &str = "win-x64";

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const PLATFORM_SUFFIX: &str = "macos-arm64";

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const PLATFORM_SUFFIX: &str = "macos-intel";

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const PLATFORM_SUFFIX: &str = "linux-x64";

/// Fallback for targets without published release archives (e.g. a
/// future linux-aarch64 build, or the mobile shells). Empty means "no
/// updater": the version check short-circuits to up-to-date instead of
/// prompting for a download that cannot exist.
#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "macos", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
)))]
pub const PLATFORM_SUFFIX: &str = "";

/// Build the versioned download URL for a given version string.
#[must_use]
pub fn download_url(version: &str) -> String {
    format!("{DOWNLOAD_BASE}/baucord-v{version}-{PLATFORM_SUFFIX}.zip")
}

/// The update for a copy installed as `baucord.app` (macOS): the whole
/// universal bundle, zipped (macos/README.md). A bare binary from the
/// per-architecture zip goes on updating from [`download_url`].
#[must_use]
pub fn app_bundle_download_url(version: &str) -> String {
    format!("{DOWNLOAD_BASE}/baucord-v{version}-macos.zip")
}

/// The release's checksums: one `<sha-256>  <file>` line for each of its
/// files, as `sha256sum` writes them (2.0).
#[must_use]
pub fn checksums_url(version: &str) -> String {
    format!("{DOWNLOAD_BASE}/baucord-v{version}-SHA256SUMS")
}

/// The SHA-256 that `sums` gives for `file`. `None` when it has no such
/// line, or more than one that disagree.
#[must_use]
pub fn checksum_of(sums: &str, file: &str) -> Option<[u8; 32]> {
    let mut found = None;
    for line in sums.lines() {
        let Some((hex, name)) = line.trim_end().split_once(' ') else {
            continue;
        };
        // Two spaces, or a space and a star: text or binary mode.
        if name.strip_prefix([' ', '*']) != Some(file) {
            continue;
        }
        let sum = sha256_from_hex(hex)?;
        if found.is_some_and(|other| other != sum) {
            return None;
        }
        found = Some(sum);
    }
    found
}

fn sha256_from_hex(hex: &str) -> Option<[u8; 32]> {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if pairs.len() != 32 || !rest.is_empty() {
        return None;
    }
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(pairs) {
        let digit = |c: u8| char::from(c).to_digit(16);
        *byte = u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok()?;
    }
    Some(out)
}

/// Is `remote` a newer version than `local`? Semantic-version order:
/// the dotted numbers first (missing ones read as 0), then a release is
/// newer than its pre-releases (`1.6.0` over `1.6.0-rc.2`), and
/// pre-releases compare by their dotted parts. A `+build` suffix is
/// ignored. A version that does not read as one is never newer (don't
/// nag the user). A pre-release build was never offered anything, its
/// `-rc.1` read as garbage.
#[must_use]
pub fn is_newer(remote: &str, local: &str) -> bool {
    match (Version::parse(remote), Version::parse(local)) {
        (Some(r), Some(l)) => r.order(&l) == std::cmp::Ordering::Greater,
        _ => false,
    }
}

struct Version<'a> {
    core: Vec<u64>,
    pre: Option<Vec<&'a str>>,
}

impl<'a> Version<'a> {
    fn parse(v: &'a str) -> Option<Self> {
        let v = v.trim().trim_start_matches('v');
        let v = v.split_once('+').map_or(v, |(v, _)| v);
        let (core, pre) = match v.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.split('.').collect())),
            Some(_) => return None,
            None => (v, None),
        };
        let core = core
            .split('.')
            .map(|c| c.parse::<u64>().ok())
            .collect::<Option<Vec<u64>>>()?;
        Some(Self { core, pre })
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let len = self.core.len().max(other.core.len());
        for i in 0..len {
            let (a, b) = (
                self.core.get(i).copied().unwrap_or(0),
                other.core.get(i).copied().unwrap_or(0),
            );
            if a != b {
                return a.cmp(&b);
            }
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => {
                for (x, y) in a.iter().zip(b.iter()) {
                    let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => x.cmp(y),
                    };
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                a.len().cmp(&b.len())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_patch_wins() {
        assert!(is_newer("0.1.40", "0.1.39"));
    }

    #[test]
    fn equal_and_older_are_not_newer() {
        assert!(!is_newer("0.1.39", "0.1.39"));
        assert!(!is_newer("0.1.38", "0.1.39"));
    }

    #[test]
    fn component_count_mismatch_reads_missing_as_zero() {
        assert!(is_newer("0.2", "0.1.9"));
        assert!(!is_newer("0.1", "0.1.0"));
    }

    #[test]
    fn the_app_bundle_has_one_universal_zip() {
        assert_eq!(
            app_bundle_download_url("1.4.0"),
            "https://baucord.com/baucord-v1.4.0-macos.zip"
        );
    }

    #[test]
    fn a_release_is_newer_than_its_pre_releases_and_those_go_in_order() {
        assert!(
            is_newer("1.6.0", "1.6.0-rc.1"),
            "the release over its candidate"
        );
        assert!(is_newer("1.6.0-rc.2", "1.6.0-rc.1"));
        assert!(is_newer("1.6.0-rc.10", "1.6.0-rc.9"), "numbers as numbers");
        assert!(is_newer("1.6.1-rc.1", "1.6.0"));
        assert!(
            !is_newer("1.6.0-rc.1", "1.6.0"),
            "a candidate is not offered over the release"
        );
        assert!(
            !is_newer("1.6.0+abc", "1.6.0"),
            "build metadata is not a version"
        );
    }

    #[test]
    fn a_file_is_found_by_its_whole_name() {
        let (a, b) = ("ab".repeat(32), "CD".repeat(32));
        let sums = format!("{a}  baucord-v2.0.0-macos.zip\n{b} *baucord-v2.0.0-linux-x64.zip\r\n");
        assert_eq!(
            checksum_of(&sums, "baucord-v2.0.0-macos.zip"),
            Some([0xAB; 32])
        );
        assert_eq!(
            checksum_of(&sums, "baucord-v2.0.0-linux-x64.zip"),
            Some([0xCD; 32])
        );
        assert_eq!(checksum_of(&sums, "macos.zip"), None);
        assert_eq!(checksum_of("<html>Not found</html>", "macos.zip"), None);
    }

    #[test]
    fn a_checksum_that_cannot_be_trusted_is_none() {
        let (a, b) = ("ab".repeat(32), "cd".repeat(32));
        assert_eq!(checksum_of("abcd  x.zip", "x.zip"), None, "too short");
        let odd = format!("{}zz  x.zip", "ab".repeat(31));
        assert_eq!(checksum_of(&odd, "x.zip"), None, "not hex");
        let two = format!("{a}  x.zip\n{b}  x.zip");
        assert_eq!(checksum_of(&two, "x.zip"), None, "two that disagree");
    }

    #[test]
    fn garbage_is_never_newer() {
        assert!(!is_newer("latest", "0.1.39"));
    }
}
