use semver::{Prerelease, Version};

pub const REPOSITORY: &str = "OtterTrove/OtterTrove";

pub fn parse_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix(['v', 'V']).unwrap_or(tag)).ok()
}

// SemVer sorts "beta10" before "beta2". Compare our compact series as beta.10 etc.
pub fn precedence(mut version: Version) -> Version {
    for stage in ["alpha", "beta", "rc"] {
        if let Some(serial) = version.pre.as_str().strip_prefix(stage)
            && !serial.is_empty()
            && serial.bytes().all(|b| b.is_ascii_digit())
            && let Ok(pre) = Prerelease::new(&format!("{stage}.{serial}"))
        {
            version.pre = pre;
            break;
        }
    }
    version.build = semver::BuildMetadata::EMPTY;
    version
}

pub fn release_url(tag: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/tag/{tag}")
}
