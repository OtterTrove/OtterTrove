use ottertrove_engine::{
    identifier,
    suffix::{Matcher, SuffixSettings},
};

#[test]
fn matches_full_versions_without_confusing_discs_or_cids() {
    let settings = SuffixSettings::default();
    settings.validate().unwrap();
    let parser = Matcher::new(&settings);
    assert_eq!(parser.parse("ABC-12-C").disc, None);
    assert_eq!(
        parser.parse("h_123abc00123uc").rule.map(|r| &r.standard),
        None
    );
    for (stem, standard, disc) in [
        ("ABC-123-C", Some("-C"), None),
        ("ABC-123_uc", Some("-UC"), None),
        ("ABC-123_CD2-UC", Some("-UC"), Some(2)),
        ("ABC-123-UC-CD2", Some("-UC"), Some(2)),
        ("ABC-123-CD3", None, Some(3)),
        ("ABC-123-UC-L", Some("-UC-L"), None),
        ("ABC-123-UCLTX", Some("-UC-LTX"), None),
        ("ABC-123.restored", Some("-RESTORED"), None),
        ("ABC-123-LEAKED-C", Some("-LC"), None),
        ("ABC-123_無碼流出", Some("-L"), None),
        ("ABC-123UC", Some("-UC"), None),
        ("ABC-123", None, None),
        ("ABC-123-AI", None, None),
        ("ABC-123.4K", None, None),
        ("ABC-123.chs", None, None),
        ("ABC-123-字幕", None, None),
        ("abc00123uc", None, None),
    ] {
        let p = parser.parse(stem);
        assert_eq!(
            (p.rule.map(|r| r.standard.as_str()), p.disc),
            (standard, disc),
            "{stem}"
        );
        assert_eq!(
            identifier::parse_text(p.base).canonical,
            if stem == "abc00123uc" {
                stem
            } else {
                "ABC-123"
            }
        );
    }
}
#[test]
fn validation_reports_both_rows_and_empty_lists_survive_roundtrip() {
    let mut s = SuffixSettings::default();
    s.rules[1].aliases.push("_ch".into());
    let err = s.validate().unwrap_err().to_string();
    assert!(err.contains("第 1 行") && err.contains("第 2 行"));
    s.rules[1].enabled = false;
    s.validate().unwrap();
    s.rules[0].standard = "-bad/name".into();
    assert!(s.validate().is_err());
    s.rules[0].standard = "".into();
    assert!(s.validate().is_err());
    s.rules.clear();
    let restored: SuffixSettings =
        serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(restored.rules.is_empty());
    assert!(restored.write_nfo);
    assert!(!restored.keep);
}
