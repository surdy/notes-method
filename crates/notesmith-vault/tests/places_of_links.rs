//! What the index has as a link to a file is what gets a new name with that file. Otherwise a link leads nowhere after it, and nobody says so.

use notesmith_core::{LinkType, VaultName, VaultPath};
use notesmith_ofm::{link_places, metadata::file_links_in, parse};
use notesmith_vault::parse_note;

/// xorshift64
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % count
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }

    fn some(&mut self, all: &[&str], most: usize) -> String {
        let count = self.below(most + 1);
        (0..count).map(|_| self.of(all)).collect()
    }
}

const NAMES: [&str; 32] = [
    "Foo", "b c", "%", "%zz", "%20", "%C3", "%C3%BC", "%ff", "%2F", "%23", "#", "#h", "/", "./",
    "../", ":", ".md", ".png", " ", "\u{a0}", "(", ")", "<", ">", "\\", "&amp;", "&sol;", "[", "]",
    "|", "\"", "\u{fc}",
];

fn link(random: &mut Random) -> String {
    let name = random.some(&NAMES, 4);
    let label = match random.below(3) {
        0 => "x [[Foo]] y".to_string(),
        1 => random.some(&NAMES, 2),
        _ => "x".to_string(),
    };
    match random.below(7) {
        0 => format!("[[{name}]]"),
        1 => format!("![[{name}|{label}]]"),
        2 => format!("[{label}]({name})"),
        3 => format!("[{label}](<{name}>)"),
        4 => format!("![{label}]({name} \"t\")"),
        5 => format!("[{label}]( {name} )"),
        _ => format!("[[{name}]]({name})"),
    }
}

/// Without the part behind a `#`, and for the links in the body, whether it is one of Markdown.
type Link = (String, bool);

fn in_body(text: &str) -> Option<[Vec<Link>; 2]> {
    let note = parse_note(&VaultName::new("v"), &VaultPath::new("n.md"), text);
    if note.links_unknown.is_some() {
        return None;
    }
    // As the index takes them.
    let links = note
        .links
        .iter()
        .filter(|it| !matches!(it.link_type, LinkType::Anchor | LinkType::ExternalLink));
    let links = links.filter_map(|it| {
        let file = it.target.split('#').next().filter(|it| !it.is_empty())?;
        Some((file.to_string(), it.is_markdown))
    });
    let places = link_places(&parse(text).unwrap()).unwrap();
    let places = places.into_iter().map(|it| (it.file, it.is_address));
    Some([links.collect(), places.collect()])
}

#[test]
fn places_in_a_text_are_those_of_its_links() {
    let random = &mut Random(0x9e37_79b9_7f4a_7c15);
    let mut found = 0;
    for _ in 0..40_000 {
        let mut text = "a ".to_string();
        for _ in 0..=random.below(3) {
            text += &link(random);
            text += random.of(&[" ", "\n", "\n\n> ", "\n- ", ""]);
        }
        let [links, places] = in_body(&text).unwrap();
        assert_eq!(links, places, "{text:?}");
        found += links.len();
    }
    assert!(found > 20_000, "{found}");
}

#[test]
fn places_in_a_property_are_those_of_its_links() {
    let random = &mut Random(0x9e37_79b9_7f4a_7c15);
    let (mut found, mut wrong) = (0, 0);
    for _ in 0..40_000 {
        let mut text = link(random);
        if random.below(3) == 0 {
            text = format!("{}{text}{}", random.some(&NAMES, 1), random.some(&NAMES, 1));
        }
        if random.below(4) == 0 {
            text += &link(random);
        }
        let note = format!("---\na: '{}'\n---\n", text.replace('\'', "''"));
        let note = parse_note(&VaultName::new("v"), &VaultPath::new("n.md"), &note);
        let links: Vec<_> = (note.property_links.into_iter())
            .map(|it| (it.target, it.is_markdown))
            .collect();
        let places = file_links_in(&text).unwrap();
        for place in places.iter().map(|it| &it.place) {
            let source = &text[place.range.clone()];
            assert!(
                !source.is_empty() && !source.contains('#'),
                "{text:?}: {source:?}"
            );
            wrong += usize::from(place.is_address && place.file.contains("%zz"));
        }
        let places: Vec<_> = (places.into_iter())
            .map(|it| (it.place.file, it.place.is_address))
            .collect();
        assert_eq!(links, places, "{text:?}");
        found += links.len();
        // What Obsidian knows as a link is one here.
        let tree = format!("---\na: '{}'\n---\n", text.replace('\'', "''"));
        let tree = parse(&tree).unwrap();
        let whole = notesmith_ofm::metadata::extract(&tree, "", &notesmith_ofm::NoFiles).unwrap();
        if let [whole] = &whole.frontmatter_links[..]
            && !text.starts_with("[[")
        {
            let file = whole.link.split('#').next().unwrap_or_default().trim();
            let wanted = Some((file.to_string(), true)).filter(|_| !file.is_empty());
            assert_eq!(links, Vec::from_iter(wanted), "{text:?}");
        }
    }
    assert!(found > 20_000 && wrong > 100, "{found} {wrong}");
}
