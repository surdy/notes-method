/// The YAML of a note, without empty lines at its end, and the text behind the properties, which is always the end of `content`. Where they
/// end is what Obsidian says: the last fence may have spaces behind it, and byte order marks may be before the first one.
pub fn extract_frontmatter(content: &str) -> (Option<String>, &str) {
    let Some(fences) = notesmith_ofm::frontmatter(content) else {
        return (None, content);
    };
    let yaml = content[fences.yaml].trim_end_matches(['\r', '\n']);
    (Some(yaml.to_string()), &content[fences.body..])
}

#[cfg(test)]
mod tests {
    use super::extract_frontmatter;

    #[test]
    fn extract_frontmatter_basic() {
        let content = "---\ntype: note\ntags: [test]\n---\n# Hello\nBody text";
        let (fm, body) = extract_frontmatter(content);
        assert!(fm.is_some());
        assert!(body.contains("# Hello"));
        assert!(!body.contains("---"));
    }

    #[test]
    fn extract_frontmatter_missing() {
        let content = "# No frontmatter\nJust body";
        let (fm, body) = extract_frontmatter(content);
        assert!(fm.is_none());
        assert_eq!(body, content);
    }

    #[test]
    fn fences_are_those_of_obsidian() {
        for (content, yaml, body) in [
            ("---\na: b\n--- \t\nc\n---\n", Some("a: b"), "c\n---\n"),
            ("\u{feff}---\r\na: b\r\n\r\n---\r\nc", Some("a: b"), "c"),
            ("---\ra: b\r---\rc", Some("a: b"), "c"),
            ("---\n---", Some(""), ""),
            ("--- \na: b\n---\n", None, "--- \na: b\n---\n"),
            ("---\na: b\n", None, "---\na: b\n"),
        ] {
            let found = extract_frontmatter(content);
            assert_eq!(found, (yaml.map(str::to_string), body), "{content:?}");
        }
    }
}
