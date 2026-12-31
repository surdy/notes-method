//! The properties of a note, from `notesmith-ofm`, in the types of the index.

use notesmith_core::{Frontmatter, PropertyLink};
use notesmith_ofm::metadata::{self, NoProperties, property_tags, wikilinks_in};
use notesmith_ofm::properties::{Data, Value};
use notesmith_ofm::{NoFiles, Refusal};
use std::collections::HashMap;
use std::ops::Range;

/// What the properties of a note say.
#[derive(Debug, Default)]
pub(crate) struct Properties {
    pub(crate) frontmatter: Option<Frontmatter>,
    pub(crate) links: Vec<PropertyLink>,
    /// Without their `#`.
    pub(crate) tags: Vec<String>,
    /// Why there are none, although something is there.
    pub(crate) unknown: Option<String>,
}

impl Properties {
    /// `top` is the note up to the end of its properties. So what is below them has no say in it, not even if it is too large to be read.
    pub(crate) fn of(top: &str) -> Self {
        Self::read(top).unwrap_or_else(|refusal| Self {
            unknown: Some(refusal.to_string()),
            ..Self::default()
        })
    }

    fn read(top: &str) -> Result<Self, Refusal> {
        let tree = notesmith_ofm::parse(top)?;
        let found = metadata::extract(&tree, "", &NoFiles)?;
        let Some(frontmatter) = found.frontmatter else {
            return Ok(Self::default());
        };
        let properties = match frontmatter.properties {
            Ok(properties) => properties,
            Err(reason) => {
                return Ok(Self {
                    unknown: reason_for(reason, frontmatter.yaml),
                    ..Self::default()
                });
            }
        };
        let markdown = found.frontmatter_links.into_iter();
        let markdown = markdown.filter(|it| !it.original.starts_with("[["));
        let mut reader = Reader {
            top,
            markdown: markdown
                .map(|it| (it.original, (it.link, it.shown)))
                .collect(),
            links: Vec::new(),
        };
        let tags = property_tags(&properties);
        let mut fields = HashMap::new();
        for (key, value) in properties.iter() {
            let key = key.text().unwrap_or_default().to_string();
            fields.insert(key, reader.value(value)?);
        }
        Ok(Self {
            frontmatter: Some(Frontmatter { fields }),
            links: reader.links,
            tags: tags.into_iter().map(str::to_string).collect(),
            unknown: None,
        })
    }
}

struct Reader<'t> {
    top: &'t str,
    /// Where a text leads that is a Markdown link, and what it shows.
    markdown: HashMap<String, (String, String)>,
    links: Vec<PropertyLink>,
}

impl Reader<'_> {
    /// It calls itself, but the parser lets no value be deeper than 512.
    fn value(&mut self, value: Value) -> Result<serde_yaml::Value, Refusal> {
        Ok(match value.data() {
            Data::Bool(value) => value.into(),
            Data::Number(number) => self.number(number, value.span()),
            Data::Text(text) => {
                self.find_links(text)?;
                text.into()
            }
            Data::List(items) => {
                let items = items.map(|it| self.value(it));
                serde_yaml::Value::Sequence(items.collect::<Result<_, _>>()?)
            }
            Data::Mapping(entries) => {
                let mut mapping = serde_yaml::Mapping::new();
                for (key, value) in entries {
                    let key = key.text().unwrap_or_default();
                    mapping.insert(key.into(), self.value(value)?);
                }
                mapping.into()
            }
            _ => serde_yaml::Value::Null,
        })
    }

    /// Whole numbers stay whole, as `3` should not say `3.0`. Obsidian rounds long ones, such as `1234567890123456789`. An index in which
    /// somebody looks for one keeps it as it is written.
    fn number(&self, value: f64, span: Range<usize>) -> serde_yaml::Value {
        if value.fract() != 0.0 {
            return value.into();
        }
        if value.abs() <= LARGEST {
            return (value as i64).into();
        }
        let text = self.top.get(span).unwrap_or_default();
        let digits = text.strip_prefix('-').unwrap_or(text);
        let is_plain = digits.bytes().all(|byte| byte.is_ascii_digit());
        match (is_plain, text.parse::<i64>(), text.parse::<u64>()) {
            (true, Ok(exact), _) => exact.into(),
            (true, _, Ok(exact)) => exact.into(),
            _ => value.into(),
        }
    }

    /// Obsidian knows only a text that is a link as a whole. For Notesmith every `[[link]]` in it counts.
    fn find_links(&mut self, text: &str) -> Result<(), Refusal> {
        if let Some((link, shown)) = self.markdown.get(text) {
            self.links.push(PropertyLink {
                target: without_part(link),
                display_text: Some(shown.clone()),
                is_markdown: true,
            });
            return Ok(());
        }
        for link in wikilinks_in(text)? {
            self.links.push(PropertyLink {
                target: without_part(&link.link),
                display_text: link.alias,
                is_markdown: false,
            });
        }
        // One to the note itself, such as `[[#a]]`, is none to a file.
        self.links.retain(|it| !it.target.is_empty());
        Ok(())
    }
}

/// JavaScript has only numbers with about 16 digits.
const LARGEST: f64 = 9_007_199_254_740_991.0;

fn without_part(link: &str) -> String {
    link.split('#')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// For people. There is nothing to say of properties that are empty.
fn reason_for(reason: NoProperties, yaml: &str) -> Option<String> {
    let is_empty = |line: &str| line.trim_start().is_empty() || line.trim_start().starts_with('#');
    let reason = match reason {
        NoProperties::Nothing if yaml.lines().all(is_empty) => return None,
        NoProperties::Nothing => "they are no list of names with values, such as `a: b`",
        NoProperties::TooLarge => "they are too large or too deep to be read",
        _ => {
            // The other parser says where, unless it is content with them.
            return Some(match serde_yaml::from_str::<serde_yaml::Value>(yaml) {
                Err(error) => format!("they are no valid YAML: {error}"),
                Ok(_) => "they are no valid YAML, or have a name twice".to_string(),
            });
        }
    };
    Some(reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(yaml: &str) -> Properties {
        Properties::of(&format!("---\n{yaml}\n---\n"))
    }

    #[test]
    fn values_have_the_types_of_obsidian() {
        let yaml = "a: 1\nb: 1.0\nc: 1.5\nd: yes\ne: true\nf:\ng: 2024-01-02\nh: [x, 2]\ni: {j: k}\n1: l\nm: 1234567890123456789\nn: -1234567890123456789\no: 18446744073709551615\np: -0";
        let found = read(yaml).frontmatter.unwrap().fields;
        let wanted = "a: 1\nb: 1\nc: 1.5\nd: 'yes'\ne: true\nf: null\ng: 2024-01-02\nh: [x, 2]\ni: {j: k}\n'1': l\nm: 1234567890123456789\nn: -1234567890123456789\no: 18446744073709551615\np: 0";
        let wanted: HashMap<String, serde_yaml::Value> = serde_yaml::from_str(wanted).unwrap();
        assert_eq!(found, wanted);
    }

    #[test]
    fn links_wherever_they_stand() {
        let link = |target: &str, text: Option<&str>, is_markdown| PropertyLink {
            target: target.to_string(),
            display_text: text.map(str::to_string),
            is_markdown,
        };
        let yaml = "a: '[[b]]'\nc: ['[[d#e|f]]', 'see [[g]] and ![[h]]']\ni: {j: '[k](l%20m.md#n)'}\no: '[p](https://q.r)'\ns: '[[#t]]'\nu: see [v](w.md)";
        let wanted = [
            link("b", None, false),
            link("d", Some("f"), false),
            link("g", None, false),
            link("h", None, false),
            link("l m.md", Some("k"), true),
        ];
        assert_eq!(read(yaml).links, wanted);
    }

    #[test]
    fn without_properties_there_is_a_reason() {
        for empty in ["", "# a", "  \n#b\n"] {
            let found = read(empty);
            assert!(
                found.frontmatter.is_none() && found.unknown.is_none(),
                "{empty:?}"
            );
        }
        for (yaml, reason) in [
            ("a: [b", "no valid YAML: "),
            ("a: 1\na: 2", "duplicate"),
            ("- a", "no list of names"),
            (&"[".repeat(600), "too large or too deep"),
        ] {
            let found = read(yaml);
            assert!(found.frontmatter.is_none() && found.links.is_empty());
            let unknown = found.unknown.unwrap();
            assert!(unknown.contains(reason), "{yaml:?}: {unknown}");
        }
    }

    #[test]
    fn the_deepest_do_no_harm() {
        let yaml = format!("a: {}'[[b]]'{}", "[".repeat(511), "]".repeat(511));
        assert_eq!(read(&yaml).links.len(), 1);
    }
}
