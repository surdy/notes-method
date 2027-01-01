//! Whether a picture surely has no size, by what the note says of sizes.
//!
//! **Nothing is laid out here, and in doubt a picture stays.** How wide a table, a column or a box is that goes by its content, and what paddings,
//! margins and borders leave, depends on all the rest of the page. A picture that is lost in an ordinary note is worse than one that stays although a strange
//! style leaves it no room. So only these count:
//!
//! - a size of its own that is nearly nothing, or a bound for it,
//! - for a width that is a part of what is around it, a block that has no width at all.
//!
//! Some elements cut off what does not fit, and then also text is not there to be seen, see [`padding`].

use super::css::{
    Letters, Resets, Said, decide, declared, is_word, length, number, only_token, tokens,
};
use super::look::SMALLEST;

/// What a declaration says of a width or a height. In the order of how much there can be to see.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Size {
    /// None at all.
    Nothing,
    /// Less than somebody can see.
    Tiny,
    /// Of what it is in.
    Part,
    /// Nothing is said. A block is then as wide as what it is in.
    #[default]
    Auto,
    Some,
}

/// What an element is for the widths of what is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    /// A part of a line, for which a width means nothing.
    #[default]
    Inline,
    /// It is as wide as what it is in.
    Block,
    /// Such as a cell. How wide it is depends on more.
    Other,
    Picture,
    /// It has no box.
    Content,
}

/// What the page and the browser say for an element, before the note does.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Frame {
    pub(super) kind: Kind,
    pub(super) width: Size,
    pub(super) height: Size,
    /// Whether nothing can be seen beside it.
    pub(super) is_cutting: bool,
    /// On both sides. What does not fit can still be seen over it.
    pub(super) padding: Size,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// Whether the block that this is in surely has no width.
    is_empty: bool,
    /// Whether nothing of what is in it can be seen, also no text.
    pub(super) is_shut: bool,
    /// Whether this is a picture that nobody can see.
    pub(super) is_nothing: bool,
    /// What the element has for these, for one further in that has the same.
    widths: Sizes,
    heights: Sizes,
}

#[derive(Clone, Copy, Debug)]
struct Sizes {
    size: Size,
    most: Size,
    least: Size,
}

impl Sizes {
    const PAGE: Self = Self {
        size: Size::Auto,
        most: Size::Auto,
        least: Size::Nothing,
    };
}

/// The names of the three for one way, with the word that says nothing.
struct Names([(&'static [&'static str], &'static str); 3]);

const WIDTHS: Names = Names([
    (&["width", "inline-size"], "auto"),
    (&["max-width", "max-inline-size"], "none"),
    (&["min-width", "min-inline-size"], "auto"),
]);
const HEIGHTS: Names = Names([
    (&["height", "block-size"], "auto"),
    (&["max-height", "max-block-size"], "none"),
    (&["min-height", "min-block-size"], "auto"),
]);

impl Room {
    pub(super) const PAGE: Self = Self {
        is_empty: false,
        is_shut: false,
        is_nothing: false,
        widths: Sizes::PAGE,
        heights: Sizes::PAGE,
    };

    /// Whether a picture that is directly in it, as wide as there is room at most, cannot be seen.
    pub(super) fn is_empty(&self) -> bool {
        self.is_empty
    }

    /// Of an element in this one. `letters` are at least as large as they can be, and `smallest` at most.
    pub(super) fn inside(
        &self,
        frame: &Frame,
        style: &str,
        letters: Letters,
        smallest: Letters,
    ) -> Self {
        // No picture of the page is wider than what it is in.
        let most = match frame.kind {
            Kind::Picture => Size::Part,
            _ => Size::Auto,
        };
        let widths = sizes(style, &WIDTHS, &self.widths, (frame.width, most), letters);
        let heights = (frame.height, Size::Auto);
        let heights = sizes(style, &HEIGHTS, &self.heights, heights, letters);
        let of_block = |size| size == Size::Nothing || size == Size::Part && self.is_empty;
        let is_little = |size| size == Size::Tiny || of_block(size);
        let is_nothing = |sizes: &Sizes| {
            is_little(sizes.least) && (is_little(sizes.size) || is_little(sizes.most))
        };
        let is_empty = match frame.kind {
            Kind::Inline | Kind::Content | Kind::Picture => self.is_empty,
            Kind::Block => {
                let is_as_around = widths.size == Size::Auto && self.is_empty;
                let has_none = is_as_around || of_block(widths.size) || of_block(widths.most);
                has_none && of_block(widths.least)
            }
            Kind::Other => false,
        };
        let is_narrow = is_nothing(&widths) || frame.kind == Kind::Block && is_empty;
        let is_shut =
            frame.is_cutting && is_narrow && padding(style, frame.padding, smallest) != Size::Some;
        Self {
            is_empty,
            is_shut: self.is_shut || is_shut,
            is_nothing: frame.kind == Kind::Picture
                && (is_nothing(&widths) || is_nothing(&heights)),
            widths,
            heights,
        }
    }
}

fn sizes(
    style: &str,
    Names([size, most, least]): &Names,
    around: &Sizes,
    (page, page_most): (Size, Size),
    letters: Letters,
) -> Sizes {
    let is_height = size.0.contains(&"height");
    let find = |&(names, nothing): &(_, &str), inherit, initial, page| {
        let resets = Resets {
            inherit,
            initial,
            unset: initial,
            revert: initial,
            revert_layer: page,
        };
        let said = declared(style, names).map(|(_, value)| {
            // Nothing around it has a height that is known, and then a part of it means nothing.
            let of_part = || (is_height && value.ends_with('%')).then_some((Size::Some, true));
            let said = resets.find(value).or_else(of_part);
            let said = said.or_else(|| size_of(value, letters));
            said.or_else(|| match only_token(value)? {
                word if word == nothing => Some((initial, true)),
                "auto" | "none" => None,
                word => is_word(word).then_some((Size::Some, false)),
            })
        });
        // What is not sure counts as the larger one here.
        decide(said, page, Ord::max)
    };
    Sizes {
        size: find(size, around.size, Size::Auto, page),
        most: find(most, around.most, Size::Auto, page_most),
        least: find(least, around.least, Size::Nothing, Size::Nothing),
    }
}

/// The smaller one of the two sides, as nobody knows here which way the text goes.
///
/// It is about text, so unlike for the sizes, **what is not sure counts as the smaller one here**.
fn padding(style: &str, page: Size, letters: Letters) -> Size {
    const LEFT: [&str; 4] = [
        "padding",
        "padding-inline",
        "padding-left",
        "padding-inline-start",
    ];
    const RIGHT: [&str; 4] = [
        "padding",
        "padding-inline",
        "padding-right",
        "padding-inline-end",
    ];
    let resets = Resets {
        inherit: Size::Nothing,
        initial: Size::Nothing,
        unset: Size::Nothing,
        revert: Size::Nothing,
        revert_layer: page,
    };
    // How much a part of something is, is not known here.
    let of_token = |token| match number(token)? {
        (_, "%") => Some(Size::Nothing),
        _ => length(token, letters).map(of_pixels),
    };
    // With these, the start could be either of the two.
    let has_sides = style.contains("padding-left") || style.contains("padding-right");
    let of_side = |names, is_left: bool| {
        let said = declared(style, names).map(|(name, value)| {
            resets.find(value).or_else(|| {
                let all: Option<Vec<_>> = tokens(value).map(of_token).collect();
                let size = match (name, all?.as_slice()) {
                    (_, [one]) => *one,
                    ("padding-inline", [left, right]) | ("padding", [_, right, _, left]) => {
                        if is_left {
                            *left
                        } else {
                            *right
                        }
                    }
                    ("padding", [_, both] | [_, both, _]) => *both,
                    _ => return None,
                };
                let is_by_text = matches!(name, "padding-inline-start" | "padding-inline-end");
                Some((size, !(is_by_text && has_sides)))
            })
        });
        decide(said, page, Ord::min)
    };
    of_side(&LEFT, true).min(of_side(&RIGHT, false))
}

/// Nothing if a browser does not take it, as for `0deg`.
fn size_of(value: &str, letters: Letters) -> Said<Size> {
    let token = only_token(value)?;
    let (number, unit) = number(token)?;
    let is_part = unit == "%";
    let pixels = if is_part {
        number
    } else {
        length(token, letters)?
    };
    let size = match unit {
        _ if number == 0.0 => Size::Nothing,
        "%" => Size::Part,
        // How wide these are depends on the font.
        "ex" | "ch" | "lh" => Size::Some,
        _ => of_pixels(pixels),
    };
    Some((size, true))
}

fn of_pixels(size: f64) -> Size {
    if size <= 0.0 {
        Size::Nothing
    } else if size < SMALLEST {
        Size::Tiny
    } else {
        Size::Some
    }
}

/// Of an attribute. It is a number, and all behind it but a `%` means nothing.
pub(super) fn size_of_attribute(value: &str) -> Size {
    let value = value.trim_start();
    let digits = value.trim_start_matches(|it: char| it.is_ascii_digit() || it == '.');
    let length = value.len() - digits.len();
    match value.get(..length).and_then(number) {
        Some((size, "")) if digits.starts_with('%') && size > 0.0 => Size::Part,
        Some((size, "")) => of_pixels(size),
        _ => Size::Auto,
    }
}
