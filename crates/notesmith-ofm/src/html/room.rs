//! How much room there is for a picture, by the widths of the note.
//!
//! A picture on the page is never wider than what it is in. So a `width` of 0 around it hides it, and all that a margin or a padding takes away counts too.
//! Only widths, as nothing but a picture can have a height, see `style.rs`. Text runs out of what is too narrow for it, but for the few elements that
//! cut it off.
//!
//! These are not the widths of the page itself, for which all of it would have to be drawn. **Where one depends on other things, it is
//! the least that it can be.**

use super::css::{
    Letters, Resets, Said, decide, declared, is_word, length, number, only_token, tokens,
};
use super::look::SMALLEST;

/// In `px`, for a window that is not large.
const PAGE: f64 = 600.0;
/// Of a box that is as wide as what is in it.
const LOOSE: f64 = 100.0;
/// Of a line of a border without a width.
const LINE: f64 = 3.0;
/// What the browser has beside the elements for which it or the page has something there.
const BESIDE: f64 = 40.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Width {
    /// As much as there is, or as the picture has itself. For a bound, that there is none.
    #[default]
    Auto,
    /// In `px`.
    Px(f64),
    /// Of what it is in.
    Part(f64),
    /// By what is in it: as narrow as that can be, at most as wide as there is room, and as wide as it wants to be.
    Least,
    Fit,
    Most,
}

/// What an element is for the widths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    /// A part of a line. A width means nothing for it.
    #[default]
    Inline,
    Block,
    /// A block whose text moves through it. In what goes by its content it can be of no width.
    Moving,
    /// A block that is as wide as what is in it.
    Loose,
    /// With a width of its own, that does not depend on where it is.
    Control,
    Table,
    /// Between a table and its cells.
    Rows,
    Cell,
    Picture,
    /// It has no box.
    Content,
}

/// What the page and the browser say for an element, before the note does. The sides are from the top to the right, and in `px`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Frame {
    pub(super) kind: Kind,
    pub(super) width: Width,
    pub(super) height: Width,
    pub(super) margin: [f64; 4],
    pub(super) padding: [f64; 4],
    /// More of it, but as parts of how large the text is.
    pub(super) padding_of_text: [f64; 4],
    pub(super) border: [f64; 4],
    /// Whether it cuts off text that is wider.
    pub(super) cuts: bool,
    /// Of a table.
    pub(super) columns: Columns,
}

/// How many a table has. If it is only one, also the most that a cell says for it, in `px`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Columns {
    pub(super) count: usize,
    pub(super) width: Option<f64>,
}

impl Frame {
    pub(super) fn is_only_content(&self) -> bool {
        self.kind == Kind::Content
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// Of the block that this is in, for what is in it.
    inner: f64,
    /// What a part is of. A box that is as wide as what is in it can be narrower than its room.
    whole: f64,
    is_loose: bool,
    /// Whether it can be wider for the text that it has.
    grows: bool,
    is_shut: bool,
    is_in_table: bool,
    /// Of the table.
    columns: Columns,
    /// Of this picture.
    picture: (f64, f64),
    /// What the element has for these, for one further in that has the same.
    width: Width,
    most: Width,
    least: Width,
    is_content_box: bool,
    margin: [f64; 4],
    padding: [f64; 4],
    /// Also where there is no line.
    border: [f64; 4],
    lines: [bool; 4],
}

impl Room {
    pub(super) const PAGE: Self = Self {
        inner: PAGE,
        whole: PAGE,
        is_loose: false,
        grows: false,
        is_shut: false,
        is_in_table: false,
        columns: Columns {
            count: 0,
            width: None,
        },
        picture: (PAGE, PAGE),
        width: Width::Auto,
        most: Width::Auto,
        least: Width::Px(0.0),
        is_content_box: false,
        margin: [0.0; 4],
        padding: [0.0; 4],
        border: [LINE; 4],
        lines: [false; 4],
    };

    /// Whether nothing of what is in it can be seen, also no text.
    pub(super) fn is_shut(&self) -> bool {
        self.is_shut
    }

    pub(super) fn has_any(&self) -> bool {
        self.inner >= SMALLEST
    }

    pub(super) fn has_picture(&self) -> bool {
        self.picture.0 >= SMALLEST && self.picture.1 >= SMALLEST
    }

    pub(super) fn width_of_cell(&self) -> Option<f64> {
        match (self.width, self.most) {
            (Width::Px(width), Width::Px(most)) => Some(width.min(most)),
            (Width::Px(width), _) => Some(width),
            _ => None,
        }
    }

    /// Which of the columns it is does not count, so all are as narrow.
    pub(super) fn narrow(&mut self, column: &Self) {
        if column.width != Width::Auto {
            let width = self.px(column.width).unwrap_or(0.0);
            self.inner = self.inner.min(width);
            self.whole = self.whole.min(width);
            self.columns = Columns {
                count: 1,
                width: Some(width),
            };
        }
    }

    /// Of an element in this one.
    pub(super) fn inside(&self, frame: &Frame, style: &str, letters: Letters) -> Self {
        let most = match frame.kind {
            Kind::Picture => Width::Part(1.0),
            _ => Width::Auto,
        };
        let mut room = Self {
            width: self.width_in(style, &["width", "inline-size"], frame.width, letters),
            most: self.most_in(style, &["max-width", "max-inline-size"], most, letters),
            least: self.least_in(
                style,
                &["min-width", "min-inline-size"],
                self.least,
                letters,
            ),
            is_content_box: self.is_content_box_in(style),
            ..*self
        };
        let mut padding = frame.padding;
        for (all, part) in padding.iter_mut().zip(frame.padding_of_text) {
            *all += part * letters.size;
        }
        // A border that has no line yet is as wide as any if it gets one.
        let border = frame.border.map(|it| if it > 0.0 { it } else { LINE });
        // Which side is which can depend on the way that the text goes, and that on the text.
        let of_way = |sides: &'static [(Side, Names); 4]| {
            let (mut all, mut lines) = ([[0.0; 4]; 3], [false; 4]);
            for (at, (side, names)) in sides.iter().enumerate() {
                let taken = [
                    (names.margin, (&frame.margin, &self.margin)),
                    (names.padding, (&padding, &self.padding)),
                    (names.border, (&border, &self.border)),
                ]
                .map(|(names, own)| self.beside(style, names, side, own, letters));
                for (kind, taken) in all.iter_mut().zip(taken) {
                    if let Some(it) = kind.get_mut(at) {
                        *it = taken;
                    }
                }
                if let Some(it) = lines.get_mut(at) {
                    *it = self.has_line(style, names.line, side, frame);
                }
            }
            (all, lines)
        };
        let (one, other) = (of_way(&SIDES), of_way(&OTHER_SIDES));
        let widths = |([margin, padding, border], lines): &([[f64; 4]; 3], [bool; 4])| {
            (
                across(margin),
                across(padding) + across(&drawn(border, lines)),
            )
        };
        let (of_one, of_other) = (widths(&one), widths(&other));
        let margin = of_one.0.max(of_other.0);
        let taken = of_one.1.max(of_other.1);
        ([room.margin, room.padding, room.border], room.lines) = one;
        room.columns = Columns::default();
        let content = |width: f64, taken: f64| {
            let taken = if room.is_content_box { 0.0 } else { taken };
            (width - taken).max(0.0)
        };
        let bound = |width: Width| self.px(width).map(|it| content(it, taken));
        match frame.kind {
            Kind::Inline | Kind::Content | Kind::Rows => {
                return Self {
                    inner: self.inner,
                    columns: self.columns,
                    ..room
                };
            }
            Kind::Picture => {
                // One that goes by its content is as wide as the picture is itself.
                let width = bound(room.width).unwrap_or(PAGE);
                let width = width.min(bound(room.most).unwrap_or(PAGE));
                let width = width.max(bound(room.least).unwrap_or(0.0));
                room.picture = (width, self.height_in(style, frame, &room, letters));
                return room;
            }
            _ => {}
        }
        let free = match frame.kind {
            Kind::Control => PAGE,
            // The note can only make it narrow, as the page has nothing that does.
            Kind::Cell if self.columns.count > 1 && self.inner < PAGE / 2.0 => {
                self.inner / self.columns.count as f64
            }
            _ => self.inner - margin,
        };
        let is_alone = frame.kind == Kind::Cell && self.columns.count <= 1;
        let free_inside = (free - taken).max(0.0);
        let width = match room.width {
            // All cells of a column are as wide, and a single one is as wide as its table.
            Width::Auto | Width::Part(_) if is_alone => {
                let width = self.columns.width.map(|it| content(it, taken));
                width.map_or(free_inside, |it| it.min(free_inside))
            }
            Width::Auto | Width::Fit => free_inside,
            Width::Least => 0.0,
            Width::Most if frame.kind == Kind::Cell => free_inside.min(LOOSE),
            Width::Most => LOOSE,
            width if frame.kind == Kind::Cell => bound(width).unwrap_or(0.0).min(free_inside),
            width => bound(width).unwrap_or(0.0),
        };
        let most = match room.most {
            Width::Auto | Width::Most => f64::INFINITY,
            Width::Least => 0.0,
            Width::Fit => free_inside,
            most => bound(most).unwrap_or(0.0),
        };
        let is_sized = match room.width {
            Width::Px(_) => true,
            Width::Part(_) => !is_alone,
            _ => false,
        };
        let by_content = |it| matches!(it, Width::Least | Width::Fit | Width::Most);
        let grows = matches!(frame.kind, Kind::Loose | Kind::Table)
            || frame.kind == Kind::Cell && !is_alone
            || by_content(room.width);
        let is_loose = grows || by_content(room.most);
        let is_least = room.most == Width::Least && free_inside >= SMALLEST;
        room.grows = !is_sized && (grows || is_least || self.grows);
        room.inner = width.min(most).max(bound(room.least).unwrap_or(0.0));
        room.is_loose = !is_sized && (is_loose || self.is_loose);
        room.whole = match room.is_loose || frame.kind == Kind::Moving {
            true => room.inner.min(LOOSE),
            false => room.inner,
        };
        let cuts = frame.cuts || declared(style, &["overflow-x"]).next().is_some();
        let is_known = !room.grows || frame.kind == Kind::Moving;
        if cuts && is_known && room.inner < SMALLEST {
            // Text is cut off behind the padding only. A part of what this is in can be nothing.
            let nothing = Self {
                inner: 0.0,
                padding: [0.0; 4],
                ..*self
            };
            let of_side = |(side, names): &(Side, Names)| {
                let own = (&padding, &nothing.padding);
                nothing.beside(style, names.padding, side, own, letters)
            };
            let [_, right, _, left] = &SIDES;
            room.is_shut |= room.inner + of_side(right) + of_side(left) < SMALLEST;
        }
        if frame.kind == Kind::Table {
            // The app has a box around it that cuts it off.
            room.is_shut |= !self.is_in_table && !self.grows && !self.has_any();
            room.is_in_table = true;
            room.columns = frame.columns;
            let gap = spacing(style, letters) * (frame.columns.count + 1) as f64;
            room.inner = (room.inner - gap).max(0.0);
            room.whole = room.whole.min(room.inner);
        }
        room
    }

    /// Nothing if it depends on what is in it.
    fn px(&self, width: Width) -> Option<f64> {
        match width {
            Width::Px(width) => Some(width),
            // All of it is as wide as there is room, also if that is not known.
            Width::Part(part) if part >= 1.0 => Some(self.inner * part),
            Width::Part(part) => Some(self.whole * part),
            _ => None,
        }
    }

    fn lesser(&self, one: Width, other: Width) -> Width {
        let size = |width| match width {
            Width::Least => 0.0,
            width => self.px(width).unwrap_or(f64::INFINITY),
        };
        if size(other) < size(one) { other } else { one }
    }

    fn width_in(
        &self,
        style: &str,
        names: &'static [&'static str],
        page: Width,
        letters: Letters,
    ) -> Width {
        let resets = Resets {
            inherit: self.width,
            initial: Width::Auto,
            unset: Width::Auto,
            revert: Width::Auto,
            revert_layer: page,
        };
        let said = declared(style, names).map(|(_, value)| {
            let word = || match only_token(value)? {
                "auto" => Some((Width::Auto, true)),
                token => by_content(token),
            };
            let said = resets.find(value).or_else(|| of_box(value, letters));
            said.or_else(word)
        });
        decide(said, page, |one, other| self.lesser(one, other))
    }

    fn most_in(
        &self,
        style: &str,
        names: &'static [&'static str],
        page: Width,
        letters: Letters,
    ) -> Width {
        let resets = Resets {
            inherit: self.most,
            initial: Width::Auto,
            unset: Width::Auto,
            revert: Width::Auto,
            revert_layer: page,
        };
        let said = declared(style, names).map(|(_, value)| {
            let word = || match only_token(value)? {
                "none" => Some((Width::Auto, true)),
                "auto" => None,
                token => by_content(token),
            };
            let said = resets.find(value).or_else(|| of_box(value, letters));
            said.or_else(word)
        });
        decide(said, page, |one, other| self.lesser(one, other))
    }

    fn least_in(
        &self,
        style: &str,
        names: &'static [&'static str],
        inherit: Width,
        letters: Letters,
    ) -> Width {
        const NONE: Width = Width::Px(0.0);
        let resets = Resets {
            inherit,
            initial: NONE,
            unset: NONE,
            revert: NONE,
            revert_layer: NONE,
        };
        let said = declared(style, names).map(|(_, value)| {
            let word = || match only_token(value)? {
                "none" => None,
                // It can be wider with one that goes by its content.
                word => is_word(word).then_some((NONE, true)),
            };
            let said = resets.find(value).or_else(|| of_box(value, letters));
            said.or_else(word)
        });
        decide(said, NONE, |one, other| self.lesser(one, other))
    }

    fn is_content_box_in(&self, style: &str) -> bool {
        let resets = Resets {
            inherit: self.is_content_box,
            initial: true,
            unset: true,
            revert: true,
            revert_layer: false,
        };
        let said = declared(style, &["box-sizing"]).map(|(_, value)| {
            resets.find(value).or_else(|| match only_token(value)? {
                "content-box" => Some((true, true)),
                "border-box" => Some((false, true)),
                word => is_word(word).then_some((false, false)),
            })
        });
        decide(said, false, |one, other| one && other)
    }

    /// Of a picture. A part of a height is nothing, as nothing around it has one.
    fn height_in(&self, style: &str, frame: &Frame, room: &Self, letters: Letters) -> f64 {
        let taken = |[top, _, bottom, _]: [f64; 4]| top + bottom;
        let taken = taken(room.padding) + taken(drawn(&room.border, &room.lines));
        let content = |height: Width| match height {
            Width::Px(height) if room.is_content_box => Some(height),
            Width::Px(height) => Some((height - taken).max(0.0)),
            // For some browsers it is a part of the picture.
            Width::Part(part) if part * LOOSE < SMALLEST => Some(0.0),
            _ => None,
        };
        let none = Self::PAGE;
        let height = none.width_in(style, &["height", "block-size"], frame.height, letters);
        let most = none.most_in(
            style,
            &["max-height", "max-block-size"],
            Width::Auto,
            letters,
        );
        let least = none.least_in(
            style,
            &["min-height", "min-block-size"],
            Width::Px(0.0),
            letters,
        );
        let height = content(height).unwrap_or(PAGE);
        let height = height.min(content(most).unwrap_or(PAGE));
        height.max(content(least).unwrap_or(0.0))
    }

    /// How much a margin, a padding or a border takes on a side, in `px`.
    fn beside(
        &self,
        style: &str,
        names: &'static [&'static str],
        side: &Side,
        (page, around): (&[f64; 4], &[f64; 4]),
        letters: Letters,
    ) -> f64 {
        let of = |all: &[f64; 4]| all.get(side.at).copied().unwrap_or(0.0);
        let page = of(page);
        let is_border = names.contains(&"border");
        let nothing = if is_border { LINE } else { 0.0 };
        let resets = Resets {
            inherit: of(around),
            initial: nothing,
            unset: nothing,
            revert: if page > 0.0 && !is_border {
                page.max(BESIDE)
            } else {
                page
            },
            revert_layer: page,
        };
        let said = declared(style, names).map(|(name, value)| {
            let word = || is_word(value).then_some((0.0, false));
            let said = resets.find(value).or_else(|| match name {
                _ if name.starts_with("border") && !name.ends_with("-width") => {
                    border(value, letters).map(|((width, _), is_sure)| (width, is_sure))
                }
                _ => {
                    // One that is wrong makes nothing of all of them.
                    let all = tokens(value).all(|it| self.taken(name, it, letters).is_some());
                    let one = one_of(name, value, side).filter(|_| all)?;
                    self.taken(name, one, letters)
                }
            });
            said.or_else(word)
        });
        decide(said, page, f64::max)
    }

    /// Whether the border of a side has a line. Without one it takes nothing.
    fn has_line(
        &self,
        style: &str,
        names: &'static [&'static str],
        side: &Side,
        frame: &Frame,
    ) -> bool {
        let of = |all: &[f64; 4]| all.get(side.at).is_some_and(|it| *it > 0.0);
        let page = of(&frame.border);
        let resets = Resets {
            inherit: self.lines.get(side.at).copied().unwrap_or(false),
            initial: false,
            unset: false,
            revert: page,
            revert_layer: page,
        };
        let said = declared(style, names).map(|(name, value)| {
            let said = resets.find(value).or_else(|| {
                if name.ends_with("-style") {
                    let all = tokens(value).all(|it| is_line(it).is_some());
                    let one = one_of(name, value, side).filter(|_| all)?;
                    return Some((is_line(one)?, true));
                }
                let letters = Letters {
                    size: 1.0,
                    line: 1.0,
                };
                border(value, letters).map(|((_, has_line), is_sure)| (has_line, is_sure))
            });
            said.or_else(|| is_word(value).then_some((false, false)))
        });
        decide(said, page, |one, other| one || other)
    }

    /// By a width of a margin, a padding or a border.
    fn taken(&self, name: &str, token: &str, letters: Letters) -> Said<f64> {
        let width = match token {
            "auto" if name.starts_with("margin") => 0.0,
            _ if name.starts_with("border") => width_of_line(token, letters)?,
            _ => match of_box(token, letters)?.0 {
                Width::Px(width) => width,
                Width::Part(part) => part * self.inner,
                _ => return None,
            },
        };
        // These go by the font, and with another one they take more.
        let is_of_font = matches!(number(token), Some((_, "ex" | "ch")));
        Some((if is_of_font { width * 1.25 } else { width }, true))
    }
}

/// How wide a border is where it has a line.
fn drawn(border: &[f64; 4], lines: &[bool; 4]) -> [f64; 4] {
    let mut drawn = *border;
    for (width, has_line) in drawn.iter_mut().zip(lines) {
        if !has_line {
            *width = 0.0;
        }
    }
    drawn
}

fn across(sides: &[f64; 4]) -> f64 {
    let [_, right, _, left] = sides;
    right + left
}

/// A word for a width that goes by what is in it.
fn by_content(token: &str) -> Said<Width> {
    Some(match token {
        "min-content" => (Width::Least, true),
        "max-content" => (Width::Most, true),
        "fit-content" => (Width::Fit, true),
        "stretch" => (Width::Part(1.0), false),
        _ => return is_word(token).then_some((Width::Auto, false)),
    })
}

fn of_box(value: &str, letters: Letters) -> Said<Width> {
    let token = only_token(value)?;
    let width = match number(token)? {
        (number, "%") => Width::Part(number / 100.0),
        _ => Width::Px(length(token, letters)?),
    };
    Some((width, true))
}

fn width_of_line(token: &str, letters: Letters) -> Option<f64> {
    match token {
        "thin" => Some(1.0),
        "medium" => Some(LINE),
        "thick" => Some(5.0),
        _ => length(token, letters),
    }
}

/// Of a property that says all about a border in one: how wide it is, and if there is a line.
fn border(value: &str, letters: Letters) -> Said<(f64, bool)> {
    let (mut width, mut line, mut has_colour, mut is_sure) = (None, None, false, true);
    for token in tokens(value) {
        if let Some(it) = width_of_line(token, letters) {
            width.replace(it).is_none().then_some(())?;
        } else if let Some(it) = is_line(token) {
            line.replace(it).is_none().then_some(())?;
        } else {
            let (_, is_known) = super::colour::colour(token)?;
            is_sure &= is_known;
            (!std::mem::replace(&mut has_colour, true)).then_some(())?;
        }
    }
    Some(((width.unwrap_or(LINE), line == Some(true)), is_sure))
}

fn is_line(token: &str) -> Option<bool> {
    match token {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

/// Of a table, also if the page has its cells without a space between them.
fn spacing(style: &str, letters: Letters) -> f64 {
    let said = declared(style, &["border-spacing"]).map(|(_, value)| {
        let mut all = tokens(value);
        let one = length(all.next()?, letters)?;
        Some((one, true))
    });
    decide(said, 0.0, f64::max)
}

/// A side, and how the text goes.
struct Side {
    /// Its place in the order of CSS.
    at: usize,
    /// Whether it is the later one of two for text that goes from the left, or for the other way the first.
    is_end: bool,
}

struct Names {
    margin: &'static [&'static str],
    padding: &'static [&'static str],
    border: &'static [&'static str],
    line: &'static [&'static str],
}

macro_rules! side {
    ($at:literal, $is_end:literal, $side:literal, $axis:literal, $way:literal) => {
        (
            Side {
                at: $at,
                is_end: $is_end,
            },
            Names {
                margin: &[
                    "margin",
                    concat!("margin-", $side),
                    concat!("margin-", $axis),
                    concat!("margin-", $axis, "-", $way),
                ],
                padding: &[
                    "padding",
                    concat!("padding-", $side),
                    concat!("padding-", $axis),
                    concat!("padding-", $axis, "-", $way),
                ],
                border: &[
                    "border",
                    "border-width",
                    concat!("border-", $side),
                    concat!("border-", $side, "-width"),
                    concat!("border-", $axis),
                    concat!("border-", $axis, "-width"),
                    concat!("border-", $axis, "-", $way),
                    concat!("border-", $axis, "-", $way, "-width"),
                ],
                line: &[
                    "border",
                    "border-style",
                    concat!("border-", $side),
                    concat!("border-", $side, "-style"),
                    concat!("border-", $axis),
                    concat!("border-", $axis, "-style"),
                    concat!("border-", $axis, "-", $way),
                    concat!("border-", $axis, "-", $way, "-style"),
                ],
            },
        )
    };
}

/// With text from the left to the right, and then from the right to the left.
static SIDES: [(Side, Names); 4] = [
    side!(0, false, "top", "block", "start"),
    side!(1, true, "right", "inline", "end"),
    side!(2, true, "bottom", "block", "end"),
    side!(3, false, "left", "inline", "start"),
];
static OTHER_SIDES: [(Side, Names); 4] = [
    side!(0, false, "top", "block", "start"),
    side!(1, false, "right", "inline", "start"),
    side!(2, true, "bottom", "block", "end"),
    side!(3, true, "left", "inline", "end"),
];

/// What a value with one width for each side has for this one.
fn one_of<'s>(name: &str, value: &'s str, side: &Side) -> Option<&'s str> {
    let mut all = tokens(value);
    let four = [all.next(), all.next(), all.next(), all.next()];
    let count = four.iter().flatten().count();
    let is_whole = all.next().is_none();
    let at = match name {
        "margin" | "padding" | "border-width" | "border-style" if is_whole => match count {
            1 => 0,
            2 => side.at % 2,
            3 if side.at == 3 => 1,
            _ => side.at,
        },
        _ if count == 1 => 0,
        _ if count == 2 && (name.contains("-inline") || name.contains("-block")) => {
            let is_one_side = name.contains("-start") || name.contains("-end");
            (!is_one_side).then_some(usize::from(side.is_end))?
        }
        _ => return None,
    };
    *four.get(at)?
}
