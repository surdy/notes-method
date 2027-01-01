//! A page in one text, so that a test can say all of it.

use notesmith_ofm::html::{Options, Part, write_parts};
use notesmith_ofm::{Document, Refusal, Resolver};

const KEY: &str = "5eed0f7e575eed0f";

/// The page of a note, with each part in its place and without the marks of tasks. `most_html` is for the page without the path of the note. **A browser can read
/// it as another tree than the parts**, see `notesmith-ofm-browser`.
pub fn write(
    note: &Document,
    path: &str,
    options: &Options,
    resolver: &dyn Resolver,
) -> Result<String, Refusal> {
    let options = Options {
        most_html: options.most_html.saturating_add(path.len()),
        ..*options
    };
    let key = u64::from_str_radix(KEY, 16).unwrap();
    let page = write_parts(note, path, &options, key, resolver)?;
    let mut shown = 1;
    let html = joined(&page.parts, 0, &mut shown);
    assert_eq!(shown, page.parts.len(), "a part is lost: {page:?}");
    Ok(html)
}

fn joined(parts: &[Part], number: usize, shown: &mut usize) -> String {
    let mut text = String::new();
    let mut rest = parts[number].html.as_str();
    // Its quotes are escaped where the tag is text, as in a `textarea` that does not end.
    while let Some((before, behind)) = rest.split_once(" data-ns-") {
        text += before;
        let (name, value) = behind.split_once('=').unwrap();
        let quote = if value.starts_with('"') {
            "\""
        } else {
            "&quot;"
        };
        let value = value.strip_prefix(quote).unwrap();
        let (value, behind) = value.split_once(quote).unwrap();
        let number = value.strip_prefix(KEY).unwrap().trim().parse().unwrap();
        rest = behind;
        if name == "mark" {
            continue;
        }
        assert_eq!((name, quote), ("part", "\""));
        rest = rest.strip_prefix('>').unwrap();
        *shown += 1;
        let Part { frame, html, .. } = &parts[number];
        text += ">";
        // The card of a file has no place for a content.
        if frame.contains("<div class=\"markdown-preview-view") {
            let start = frame.strip_suffix("</div></div>").unwrap();
            text += start;
            text += &joined(parts, number, shown);
            text += "</div></div>";
        } else {
            assert_eq!(html, "");
            text += frame;
        }
    }
    text + rest
}
