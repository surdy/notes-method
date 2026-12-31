//! Whether somebody who reads the page can see something there, by the styles of the note.
//!
//! What nobody can see is not in a copy: whoever copies a note would give it away without knowing. Several styles can do that together, and one further
//! in can undo it, so this goes along with the elements. It knows what `style.rs` lets through, and what the page has styles for itself.
//!
//! **What is not surely understood never makes that something is seen**, see [`decide`]. A value that a browser does not take counts for nothing.
//!
//! **Not found:** text in the colour of what is behind it, such as white on white, and what a picture shows itself. To know that, the page would
//! have to be drawn.

use super::colour::{Colour, colour, gradient};
use super::css::{
    Letters, Resets, Said, between_commas, decide, declared, is_reset, is_word, length, number,
    only_token, part, tokens,
};
use super::room::{Frame, Room};

/// Paler than this, as a part of what is there without it, and nobody can read it.
const PALEST: f64 = 0.05;
/// In `px`. Smaller, and nobody can read it, or see what a picture has.
pub(super) const SMALLEST: f64 = 3.0;
/// The text of the page.
const PAGE: Letters = Letters {
    size: 16.5,
    line: 1.62,
};
/// How large the text is for a browser, and so for `medium`.
const MEDIUM: f64 = 16.0;
/// How high a line is at least if the note leaves that to the browser.
const LOWEST_LINE: f64 = 1.1;
/// `style.rs` lets no more through in one declaration.
const MOST_SHADOWS: usize = 4;

/// How what is in an element looks. The numbers are parts of 1.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// Of all that is in it. Nothing further in can undo that.
    opacity: f64,
    /// Of this element alone.
    own_opacity: f64,
    colour: f64,
    shadows: [Colour; MOST_SHADOWS],
    /// Of a background that is only where the letters are.
    behind: f64,
    letters: Letters,
    room: Room,
    is_in_highlight: bool,
    /// Whether the text would have no colour, or no size, without what the page says for the element itself.
    needs_colour: bool,
    needs_size: bool,
}

/// How large the text of an element is, if the note does not say it.
#[derive(Clone, Copy, Default)]
pub(super) enum Size {
    #[default]
    Around,
    /// In `px`.
    Fixed(f64),
    /// As a part of the text around it.
    Of(f64),
}

impl Size {
    fn from(self, around: f64) -> f64 {
        match self {
            Self::Around => around,
            Self::Fixed(size) => size,
            Self::Of(part) => part * around,
        }
    }
}

/// What is said for an element itself, before the note does.
#[derive(Clone, Copy, Default)]
pub(super) struct Own {
    /// By the page. With that is what the browser has, and what the page does not say otherwise.
    pub(super) has_colour: bool,
    pub(super) size: Size,
    /// By the browser alone, for a note that takes back what the page says.
    pub(super) has_colour_of_browser: bool,
    pub(super) size_of_browser: Size,
    /// How high its lines are, if that is not as around it.
    pub(super) line: Option<f64>,
    pub(super) has_background: bool,
    pub(super) has_no_shadow: bool,
    /// An ordinary one has no colour.
    pub(super) is_highlight: bool,
    pub(super) frame: Frame,
}

impl Look {
    pub(super) const PAGE: Self = Self {
        opacity: 1.0,
        own_opacity: 1.0,
        colour: 1.0,
        shadows: [Colour::NONE; MOST_SHADOWS],
        behind: 0.0,
        letters: PAGE,
        room: Room::PAGE,
        is_in_highlight: false,
        needs_colour: false,
        needs_size: false,
    };

    /// Whether anything of the element is there to be seen, also a picture.
    pub(super) fn is_there(&self) -> bool {
        self.opacity >= PALEST && !self.room.is_shut()
    }

    /// Whether this picture, film or sound is large enough to be seen.
    pub(super) fn has_room(&self) -> bool {
        self.room.has_picture()
    }

    /// Whether a sound that is directly in it can be seen.
    pub(super) fn has_room_inside(&self) -> bool {
        self.room.has_any()
    }

    pub(super) fn is_in_highlight(&self) -> bool {
        self.is_in_highlight
    }

    pub(super) fn needs_colour(&self) -> bool {
        self.needs_colour
    }

    pub(super) fn needs_size(&self) -> bool {
        self.needs_size
    }

    pub(super) fn shows_text(&self) -> bool {
        let shadows = self.shadows.iter().map(|it| it.with(self.colour));
        let strongest = shadows.fold(self.colour.max(self.behind), f64::max);
        self.opacity * strongest >= PALEST && self.letters.size >= SMALLEST
    }

    /// Of a cell, in `px`, if the note says it so.
    pub(super) fn width(&self) -> Option<f64> {
        self.room.width_of_cell()
    }

    /// For a column of the table that this is of, by the look of its `col`.
    pub(super) fn narrow(&mut self, column: &Self) {
        self.room.narrow(&column.room);
    }

    /// Of an element in this one.
    pub(super) fn inside(&self, own: &Own, style: &str) -> Self {
        let style = style.to_ascii_lowercase();
        let letters = Letters {
            size: self.size_in(own.size, own, &style),
            line: self.line_in(own, &style),
        };
        let colour = self.colour_in(own.has_colour, own, &style);
        let own_opacity = opacity_in(&style, self.own_opacity);
        let has_nothing = |of_text: f64, least: f64| of_text < least;
        let mut look = Self {
            opacity: self.opacity,
            own_opacity,
            colour,
            shadows: self.shadows_in(own, &style),
            behind: 0.0,
            letters,
            room: self.room.inside(&own.frame, &style, letters),
            is_in_highlight: self.is_in_highlight || own.is_highlight,
            needs_colour: own.has_colour && has_nothing(self.colour_in(false, own, &style), PALEST),
            needs_size: matches!(own.size, Size::Fixed(_))
                && has_nothing(self.size_in(Size::Around, own, &style), SMALLEST),
        };
        look.behind = self.behind_in(own, &style, colour);
        // Without a box of its own, nothing is paler.
        if !own.frame.is_only_content() {
            look.opacity *= own_opacity;
        }
        look
    }

    fn size_in(&self, page: Size, own: &Own, style: &str) -> f64 {
        let around = self.letters.size;
        let resets = Resets {
            inherit: around,
            initial: MEDIUM,
            unset: around,
            revert: own.size_of_browser.from(around),
            revert_layer: page.from(around),
        };
        let said = declared(style, &["font-size", "font"]).map(|(name, value)| {
            resets.find(value).or_else(|| match name {
                "font" => font(value, self.letters).map(|(it, is_sure)| (it.size, is_sure)),
                _ => size_of(only_token(value)?, self.letters),
            })
        });
        decide(said, page.from(around), f64::min)
    }

    fn line_in(&self, own: &Own, style: &str) -> f64 {
        let around = self.letters.line;
        let page = own.line.unwrap_or(around);
        let resets = Resets {
            inherit: around,
            initial: LOWEST_LINE,
            unset: around,
            revert: around,
            revert_layer: page,
        };
        let said = declared(style, &["line-height", "font"]).map(|(name, value)| {
            resets.find(value).or_else(|| match name {
                "font" => font(value, self.letters).map(|(it, is_sure)| (it.line, is_sure)),
                _ => line_of(only_token(value)?),
            })
        });
        decide(said, page, f64::min)
    }

    fn colour_in(&self, has_colour: bool, own: &Own, style: &str) -> f64 {
        let or_around = |has_colour| if has_colour { 1.0 } else { self.colour };
        let resets = Resets {
            inherit: self.colour,
            initial: 1.0,
            unset: self.colour,
            revert: or_around(own.has_colour_of_browser),
            revert_layer: or_around(has_colour),
        };
        let said = declared(style, &["color"]).map(|(_, value)| {
            let token = only_token(value)?;
            let of_colour = |(it, is_sure): (Colour, bool)| (it.with(self.colour), is_sure);
            let said = resets.find(value).or_else(|| colour(token).map(of_colour));
            said.or_else(|| is_word(token).then_some((self.colour, false)))
        });
        decide(said, or_around(has_colour), f64::min)
    }

    fn shadows_in(&self, own: &Own, style: &str) -> [Colour; MOST_SHADOWS] {
        const NONE: [Colour; MOST_SHADOWS] = [Colour::NONE; MOST_SHADOWS];
        let own = if own.has_no_shadow {
            NONE
        } else {
            self.shadows
        };
        let resets = Resets {
            inherit: self.shadows,
            initial: NONE,
            unset: self.shadows,
            revert: own,
            revert_layer: own,
        };
        let said = declared(style, &["text-shadow"]).map(|(_, value)| {
            let said = resets.find(value).or_else(|| shadows(value));
            said.or_else(|| is_word(value).then_some((NONE, value == "none")))
        });
        // Which of two is the stronger one depends on the text further in.
        decide(said, own, |_, _| NONE)
    }

    /// How strong a background is that only the letters have.
    fn behind_in(&self, own: &Own, style: &str, colour_of_text: f64) -> f64 {
        if own.frame.is_only_content() {
            return self.behind;
        }
        let around = if own.has_background { 0.0 } else { self.behind };
        let of_name = |names| {
            declared(style, names).map(move |(name, value)| match name {
                _ if is_word(value) && is_reset(value) => {
                    let paint = if value == "inherit" {
                        Paint::OTHER
                    } else {
                        Paint::NONE
                    };
                    Some((Back::all(paint), true))
                }
                "background" => background(value, colour_of_text),
                "background-image" => image(value, colour_of_text),
                _ => {
                    let (colour, is_sure) = colour(only_token(value)?)?;
                    let strength = colour.with(colour_of_text);
                    let paint = Paint::of(strength, strength, true);
                    Some((Back::all(paint), is_sure))
                }
            })
        };
        let lesser = |_, _| Back::all(Paint::OTHER);
        let back = decide(of_name(&["background"]), Back::all(Paint::NONE), lesser);
        let is_shorthand = |names| {
            let first = declared(style, names).next();
            first.is_none_or(|(name, _)| name == "background")
        };
        let mut image = back.image;
        if !is_shorthand(&["background", "background-image"]) {
            let of_image = of_name(&["background", "background-image"]);
            image = decide(of_image, Back::all(Paint::NONE), lesser).image;
            image.strength *= f64::from(u8::from(back.is_for_text));
        }
        let mut colour = back.colour;
        if !is_shorthand(&["background", "background-color"]) {
            let of_colour = of_name(&["background", "background-color"]);
            colour = decide(of_colour, Back::all(Paint::NONE), lesser).colour;
            colour.strength *= f64::from(u8::from(back.is_for_text));
        }
        if image.is_there || colour.is_there {
            // It is over that of what this is in.
            image.strength.max(colour.strength)
        } else {
            around
        }
    }
}

#[derive(Clone, Copy)]
struct Paint {
    /// Where the letters are, and nothing if it is elsewhere too.
    strength: f64,
    is_there: bool,
}

impl Paint {
    const NONE: Self = Self::of(0.0, 0.0, true);
    const OTHER: Self = Self {
        strength: 0.0,
        is_there: true,
    };

    /// `strongest` is where there is the most of it.
    const fn of(strength: f64, strongest: f64, is_for_text: bool) -> Self {
        Self {
            strength: if is_for_text { strength } else { 0.0 },
            is_there: strongest > 0.0,
        }
    }
}

/// A background. The image is over the colour.
#[derive(Clone, Copy)]
struct Back {
    image: Paint,
    colour: Paint,
    /// Whether all of it is only where the letters are.
    is_for_text: bool,
}

impl Back {
    const fn all(paint: Paint) -> Self {
        Self {
            image: paint,
            colour: paint,
            is_for_text: false,
        }
    }
}

/// Of the property that says all about a background in one.
fn background(value: &str, text: f64) -> Said<Back> {
    let mut back = Back::all(Paint::NONE);
    back.is_for_text = true;
    let mut is_sure = true;
    let mut layers = between_commas(value).peekable();
    while let Some(layer) = layers.next() {
        let (mut image, mut colour_of_layer, mut boxes) = (None, None, 0);
        let mut is_text = false;
        let (mut has_repeat, mut is_empty) = (false, true);
        for token in tokens(layer) {
            is_empty = false;
            match token {
                "border-box" | "padding-box" | "content-box" | "text" => {
                    boxes += 1;
                    is_sure &= !is_text;
                    is_text = token == "text";
                }
                "none" if image.is_none() => image = Some((0.0, 0.0)),
                "repeat" | "repeat-x" | "repeat-y" | "scroll" if !has_repeat => has_repeat = true,
                _ => {
                    if let Some((strength, is_known)) = gradient(token, text) {
                        is_sure &= is_known;
                        image.replace(strength).is_none().then_some(())?;
                    } else if let Some((colour, is_known)) = colour(token) {
                        is_sure &= is_known;
                        let other = colour_of_layer.replace(colour.with(text));
                        other.is_none().then_some(())?;
                    } else if token.contains('(') || token.starts_with('#') {
                        return None;
                    } else {
                        // Where it is and how large, which can be next to nothing.
                        is_sure = false;
                    }
                }
            }
        }
        if is_empty || boxes > 2 || colour_of_layer.is_some() && layers.peek().is_some() {
            return None;
        }
        let (strength, strongest) = image.unwrap_or_default();
        let image = Paint::of(strength, strongest, is_text);
        let is_covered = !back.is_for_text;
        if !is_covered {
            back.image.strength = back.image.strength.max(image.strength);
        }
        back.image.is_there |= image.is_there;
        back.is_for_text &= is_text || !image.is_there && layers.peek().is_some();
        if let Some(strength) = colour_of_layer {
            back.colour = Paint::of(strength, strength, back.is_for_text);
        }
    }
    Some((back, is_sure))
}

fn image(value: &str, text: f64) -> Said<Back> {
    let (mut strength, mut strongest) = (0.0_f64, 0.0_f64);
    let mut is_sure = true;
    for one in between_commas(value) {
        let one = only_token(one)?;
        if one != "none" {
            let unknown = is_word(one) && colour(one).is_none();
            let nothing = unknown.then_some(((0.0, 1.0), false));
            let (of_one, is_known) = gradient(one, text).or(nothing)?;
            is_sure &= is_known;
            strength = strength.max(of_one.0);
            strongest = strongest.max(of_one.1);
        }
    }
    Some((Back::all(Paint::of(strength, strongest, true)), is_sure))
}

fn opacity_in(style: &str, around: f64) -> f64 {
    let resets = Resets {
        inherit: around,
        initial: 1.0,
        unset: 1.0,
        revert: 1.0,
        revert_layer: 1.0,
    };
    let said = declared(style, &["opacity"]).map(|(_, value)| {
        let token = only_token(value)?;
        let said = resets.find(token);
        said.or_else(|| part(token).map(|it| (it, true)))
            .or_else(|| is_word(token).then_some((1.0, false)))
    });
    decide(said, 1.0, f64::min)
}

fn line_of(token: &str) -> Said<f64> {
    match number(token) {
        Some((number, "")) => Some((number, true)),
        Some(_) => None,
        None if token == "normal" => Some((LOWEST_LINE, true)),
        None => is_word(token).then_some((LOWEST_LINE, false)),
    }
}

fn size_of(token: &str, around: Letters) -> Said<f64> {
    if let Some((number, "%")) = number(token) {
        return Some((number / 100.0 * around.size, true));
    }
    let size = match token {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => MEDIUM,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => around.size / 1.2,
        "larger" => around.size * 1.2,
        // It is smaller in a formula only.
        "math" => around.size,
        _ if is_word(token) => return Some((around.size, false)),
        _ => length(token, around)?,
    };
    Some((size, true))
}

/// Of the property that says all about the letters in one. The size and the name of a font have to be there.
fn font(value: &str, around: Letters) -> Said<Letters> {
    const OF_THE_SYSTEM: [&str; 6] = [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ];
    if let Some(word) = only_token(value) {
        let letters = Letters {
            size: 13.0,
            line: LOWEST_LINE,
        };
        let is_known = OF_THE_SYSTEM.contains(&word);
        return match is_known {
            true => Some((letters, true)),
            false => is_word(word).then_some((around, false)),
        };
    }
    let mut all = tokens(value).peekable();
    // Slant, small capitals, weight and width, in any order. Each can be there once, or be `normal`.
    let (mut found, mut count) = ([false; 4], 0);
    while let Some(kind) = all.peek().and_then(|it| kind_of_letters(it)) {
        let word = all.next();
        count += 1;
        if let Some(kind) = kind {
            let is_again = std::mem::replace(found.get_mut(kind)?, true);
            (!is_again).then_some(())?;
        }
        let is_slant = |it: &&str| matches!(number(it), Some((0.0..=90.0, "deg")));
        if word == Some("oblique") {
            all.next_if(is_slant);
        }
    }
    (count <= 4).then_some(())?;
    let size = all.next().filter(|it| !is_reset(it))?;
    let (size, is_sure) = size_of(size, around)?;
    let mut line = LOWEST_LINE;
    if all.next_if_eq(&"/").is_some() {
        (line, _) = line_of(all.next()?).filter(|(_, is_sure)| *is_sure)?;
    }
    let first = all.next()?;
    let start = first.as_ptr() as usize - value.as_ptr() as usize;
    let mut is_known = true;
    for family in between_commas(value.get(start..)?) {
        let mut names = tokens(family);
        let first = names.next()?;
        if first.starts_with(['"', '\'']) {
            names.next().is_none().then_some(())?;
            continue;
        }
        let is_general = is_reset(first) || first == "default";
        let mut count = 0;
        for name in std::iter::once(first).chain(names) {
            is_word(name).then_some(())?;
            count += 1;
        }
        // Words that each property has are no names, but can be a part of one.
        (!is_general || count > 1).then_some(())?;
        is_known &= !is_general;
    }
    Some((Letters { size, line }, is_sure && is_known))
}

/// What a word before the size in a `font` is for. Nothing if it is not one of these, and nothing in it if it is for any of them.
fn kind_of_letters(token: &str) -> Option<Option<usize>> {
    Some(match token {
        "normal" => None,
        "italic" | "oblique" => Some(0),
        "small-caps" => Some(1),
        "bold" | "bolder" | "lighter" => Some(2),
        "condensed" | "expanded" | "extra-condensed" | "extra-expanded" | "semi-condensed"
        | "semi-expanded" | "ultra-condensed" | "ultra-expanded" => Some(3),
        _ => match number(token) {
            Some((1.0..=1000.0, "")) => Some(2),
            _ => return None,
        },
    })
}

fn shadows(value: &str) -> Said<[Colour; MOST_SHADOWS]> {
    let mut all = [Colour::NONE; MOST_SHADOWS];
    let mut is_sure = true;
    for (at, one) in between_commas(value).enumerate() {
        let (mut lengths, mut found, mut is_ended) = (0, None, false);
        for token in tokens(one) {
            if length(token, PAGE).is_some() {
                (!is_ended).then_some(())?;
                lengths += 1;
            } else {
                let (colour, is_known) = colour(token)?;
                is_sure &= is_known;
                found.replace(colour).is_none().then_some(())?;
                is_ended = lengths > 0;
            }
        }
        matches!(lengths, 2 | 3).then_some(())?;
        *all.get_mut(at)? = found.unwrap_or(Colour::TEXT);
    }
    Some((all, is_sure))
}
