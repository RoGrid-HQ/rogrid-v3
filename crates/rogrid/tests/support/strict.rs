pub fn assert_strict_luau_source(label: &str, source: &str) {
    assert_eq!(source.lines().next(), Some("--!strict"), "{label}");
    assert!(!source.contains(": any"), "{label}");
    for tail in source.split(':').skip(1) {
        let bare = tail
            .trim_start()
            .strip_prefix("any")
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
        assert!(!bare, "{label}");
    }
    let parsed = rogrid_luau::parse(source);
    assert!(!parsed.has_errors(), "{label}: {:?}", parsed.errors);
}
