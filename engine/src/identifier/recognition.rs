//! Catalog and disc identifiers recognized in filenames.

use regex::{Captures, Regex};
use std::{borrow::Cow, sync::LazyLock};

static CATALOG_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\A(?:",
        r"[a-z0-9]{7,19}",
        r"|h_[0-9]{3,4}[a-z]{1,10}[0-9]{2,5}[a-z0-9]{0,8}",
        r"|[0-9]{3}_[0-9]{4,5}",
        r"|402[a-z]{3,6}[0-9]*_[a-z]{3,8}[0-9]{5,6}",
        r"|h_[0-9]{3,4}wvr[0-9][a-z0-9_][0-9]{4,5}[a-z0-9]{0,8}",
        r")\z",
    ))
    .unwrap()
});

static WATERMARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[A-Z0-9]*2048\.COM|CARIBBEANCOM|CARIB|",
        r"(?:144|240|360|480|540|576|720|900|960|1080|1440|2160|4320)P|[24]K|FHD|HD|LT",
    ))
    .unwrap()
});

static SHORT_DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:[A-Z0-9]+\.)+(?:APP|BIZ|CC|CLUB|COM|IO|LA|ME|NET|ONE|ORG|TV|VIP|XYZ)").unwrap()
});

struct DvdRule {
    pattern: Regex,
    canonical: fn(Captures<'_>) -> String,
}

impl DvdRule {
    fn new(pattern: &str, canonical: fn(Captures<'_>) -> String) -> Self {
        Self {
            pattern: Regex::new(pattern).unwrap(),
            canonical,
        }
    }
}

fn paired(captures: Captures<'_>) -> String {
    format!("{}-{}", &captures[1], &captures[2])
}

fn padded(captures: Captures<'_>) -> String {
    format!(
        "{}-{:0>3}",
        &captures[1],
        captures[2].trim_start_matches('0')
    )
}

fn unchanged(captures: Captures<'_>) -> String {
    captures[1].to_owned()
}

static DVD_RULES: LazyLock<[DvdRule; 14]> = LazyLock::new(|| {
    [
        DvdRule::new(
            r"(?:^|[^A-Z0-9])FC2[ \t_-]*(?:PPV[ \t_-]*)?([0-9]{5,8})(?:$|[^0-9])",
            |captures| format!("FC2-{}", &captures[1]),
        ),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])HEY(?:DOUGA)?[ \t_-]*([0-9]{4})[ \t_-]+([0-9]{3,5})(?:$|[^0-9])",
            |captures| {
                let entry = &captures[2];
                let entry = if entry.len() > 3 {
                    entry.strip_prefix('0').unwrap_or(entry)
                } else {
                    entry
                };
                format!("HEYDOUGA-{}-{entry}", &captures[1])
            },
        ),
        DvdRule::new(r"(?:^|[^A-Z0-9])(GETCHU|GYUTTO)[ \t_-]*([0-9]+)", paired),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])(259LUXU)[ \t_-]+([0-9]{2,5})(?:$|[^0-9])",
            paired,
        ),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])(MKBD|MKD)[ \t_-]*S([0-9]{2,5})(?:$|[^0-9])",
            |captures| format!("{}-S{}", &captures[1], &captures[2]),
        ),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])(MK3D2DBD|S2MBD|S2M)[ \t_-]*([0-9]{2,5})(?:$|[^0-9])",
            paired,
        ),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])(IBW)[ \t_-]*([0-9]{2,5})Z(?:$|[^A-Z0-9])",
            |captures| format!("{}-{}Z", &captures[1], &captures[2]),
        ),
        DvdRule::new(
            r"(?:^|[^A-Z])([A-Z]{2,10})[ \t]*[-_]+[ \t]*([0-9]{2,5})(?:$|[^0-9])",
            padded,
        ),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])((?:RED|SKY)[0-9]{3}|EX[0-9]{4})(?:$|[^0-9])",
            unchanged,
        ),
        DvdRule::new(r"(?:^|[^A-Z])([A-Z]{2,})([0-9]{2,5})(?:$|[^0-9])", padded),
        DvdRule::new(
            r"(?:^|[^A-Z0-9])(T28|T38)[ \t_-]*([0-9]{2,5})(?:$|[^0-9])",
            paired,
        ),
        // N and K numbers consist of the first four digits, including when a filename has another digit.
        DvdRule::new(r"(?:^|[^A-Z0-9])([NK][0-9]{4})", unchanged),
        DvdRule::new(r"(?:^|[^A-Z0-9])(R18-?[0-9]{2,5})(?:$|[^0-9])", unchanged),
        DvdRule::new(
            r"(?:^|[^0-9])([0-9]{6})[ \t_-]+([0-9]{2,3})(?:$|[^0-9])",
            paired,
        ),
    ]
});

fn remove_tokens<'a>(text: &'a str, pattern: &Regex, replacement: &str) -> Cow<'a, str> {
    let bytes = text.as_bytes();
    let mut output = String::new();
    let mut end = 0;
    for token in pattern.find_iter(text) {
        let preceding = token
            .start()
            .checked_sub(1)
            .and_then(|index| bytes.get(index));
        let following = bytes.get(token.end());
        if preceding.is_some_and(u8::is_ascii_alphanumeric)
            || following.is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        output.push_str(&text[end..token.start()]);
        output.push_str(replacement);
        end = token.end();
    }
    if end == 0 {
        return Cow::Borrowed(text);
    }
    output.push_str(&text[end..]);
    Cow::Owned(output)
}

fn recognize_dvd(text: &str) -> Option<String> {
    DVD_RULES
        .iter()
        .find_map(|rule| rule.pattern.captures(text).map(rule.canonical))
}

pub(super) fn is_catalog_id(raw: &str) -> bool {
    CATALOG_ID.is_match(raw)
}

pub(super) fn dvd_id(raw: &str) -> Option<String> {
    let upper = raw.to_ascii_uppercase().replace(")(", "-");
    let cleaned = remove_tokens(&upper, &WATERMARK, "");
    if let Cow::Owned(without_domains) = remove_tokens(&cleaned, &SHORT_DOMAIN, " ")
        && let Some(id) = recognize_dvd(&without_domains)
    {
        return Some(id);
    }
    recognize_dvd(&cleaned)
}
