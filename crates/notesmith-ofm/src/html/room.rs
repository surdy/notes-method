//! Whether a picture surely has no size, by what the note says of sizes.
//!
//! **Nothing is laid out here, and in doubt a picture stays.** How wide a table, a column or a box is that goes by its content, and what paddings,
//! margins and borders leave, depends on all the rest of the page. A picture that is lost in an ordinary note is worse than one that stays although a strange
//! style leaves it no room. So only these count:
//!
//! - a size of its own that is nearly nothing, or a bound for it,
//! - for a width that is a part of what is around it, a block that has no width at all.
//!
//! Some elements cut off what does not fit, and then also text is not there to be seen, see [`paddings`].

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
    /// As that, but what is in it is beside one another, and each only as narrow as its own content lets it be.
    Row,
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
    pub(super) padding: &'static str,
    pub(super) is_table: bool,
    /// Whether `note-dress.ts` puts a box around it that no note can say anything of. Of tables, only around one that is in no other.
    pub(super) is_boxed: bool,
    pub(super) has_box_inside: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// Whether the block that this is in surely has no width.
    is_empty: bool,
    /// The same if it can have less than somebody can see. It is for text that is cut off, so here it can also be that this is not sure.
    is_tiny: bool,
    /// Whether nothing of what is in it can be seen, also no text.
    pub(super) is_shut: bool,
    /// Whether this is a picture that nobody can see.
    pub(super) is_nothing: bool,
    /// What the element has for these, for one further in that has the same.
    widths: Sizes,
    heights: Sizes,
    paddings: Paddings,
    is_in_table: bool,
}

/// At the left and at the right.
type Paddings = [Size; 2];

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
        is_tiny: false,
        is_shut: false,
        is_nothing: false,
        widths: Sizes::PAGE,
        heights: Sizes::PAGE,
        paddings: [Size::Nothing; 2],
        is_in_table: false,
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
        let is_boxed = frame.is_boxed && !(frame.is_table && self.is_in_table);
        let around = if is_boxed { &Self::PAGE } else { self };
        // No picture of the page is wider than what it is in.
        let most = match frame.kind {
            Kind::Picture => Size::Part,
            _ => Size::Auto,
        };
        let widths = sizes(style, &WIDTHS, &around.widths, (frame.width, most), letters);
        let heights = (frame.height, Size::Auto);
        let heights = sizes(style, &HEIGHTS, &around.heights, heights, letters);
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
            Kind::Row | Kind::Other => false,
        };
        let is_narrow_part = |size| size < Size::Part || size == Size::Part && self.is_tiny;
        let is_narrow = is_narrow_part(widths.least)
            && (is_narrow_part(widths.size) || is_narrow_part(widths.most));
        let is_as_around =
            self.is_tiny && widths.size == Size::Auto && is_narrow_part(widths.least);
        let is_tiny = match frame.kind {
            Kind::Inline | Kind::Content | Kind::Picture => self.is_tiny,
            Kind::Block | Kind::Row => is_narrow || is_as_around,
            Kind::Other => false,
        };
        // The writer lets a block scroll that has a table and nothing else. No note can say that.
        let is_block = frame.kind == Kind::Block;
        let is_cutting =
            frame.is_cutting || is_block && declared(style, &["overflow-x"]).next().is_some();
        let paddings = paddings(style, frame.padding, around.paddings, smallest);
        let has_padding = paddings == [Size::Some; 2];
        let is_cut = is_cutting && (is_narrow || is_block && is_tiny) && !has_padding;
        // The box around a table scrolls, and is as wide as what it is in.
        let is_cut_by_box = is_boxed && frame.is_table && self.is_tiny;
        let is_picture = frame.kind == Kind::Picture;
        let is_nothing = is_picture && (is_nothing(&widths) || is_nothing(&heights));
        // What is in `details` is in a box of the browser there, which has none of these.
        let (widths, heights, paddings) = if frame.has_box_inside {
            (Sizes::PAGE, Sizes::PAGE, Self::PAGE.paddings)
        } else {
            (widths, heights, paddings)
        };
        Self {
            is_empty,
            is_tiny,
            is_shut: self.is_shut || is_cut || is_cut_by_box,
            is_nothing,
            widths,
            heights,
            paddings,
            is_in_table: self.is_in_table || frame.is_table,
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

/// It is about text, so unlike for the sizes, **what is not sure counts as the smaller one here**. So do the two sides if the style goes by the
/// direction of the text, as nobody knows that here.
fn paddings(style: &str, page: &str, around: Paddings, letters: Letters) -> Paddings {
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
    // How much a part of something is, is not known here.
    let of_token = |token| match number(token)? {
        (_, "%") => Some(Size::Nothing),
        _ => length(token, letters).map(of_pixels),
    };
    let page = of_token(page).unwrap_or(Size::Nothing);
    let [left, right] = around;
    let smaller = left.min(right);
    let mut all = declared(style, &["padding"]);
    // With these, the start could be either of the two.
    let has_sides = left != right
        || style.contains("padding-left")
        || style.contains("padding-right")
        || all.any(|(_, value)| tokens(value).count() == 4);
    let of_side = |names, around: Size, is_left: bool| {
        let said = declared(style, names).map(|(name, value)| {
            let resets = Resets {
                inherit: if name.starts_with("padding-inline") {
                    smaller
                } else {
                    around
                },
                initial: Size::Nothing,
                unset: Size::Nothing,
                revert: Size::Nothing,
                revert_layer: page,
            };
            let said = resets.find(value).or_else(|| {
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
                Some((size, true))
            });
            let is_by_text = matches!(name, "padding-inline-start" | "padding-inline-end");
            said.map(|(size, is_sure)| (size, is_sure && !(is_by_text && has_sides)))
        });
        decide(said, page, Ord::min)
    };
    let (left, right) = (of_side(&LEFT, left, true), of_side(&RIGHT, right, false));
    if style.contains("padding-inline") {
        [left.min(right); 2]
    } else {
        [left, right]
    }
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
