//! Whether somebody who reads the page can see a text there, by the styles of the note.
//!
//! What nobody can see is not in a copy: whoever copies a note would give it away without knowing. Several styles can do that together, and one further
//! in can undo it, so this goes along with the elements. It knows what `style.rs` lets through, and what the page has styles for itself. A value
//! that a browser does not take counts for nothing here either.
//!
//! **Not found:** text in the colour of what is behind it, such as white on white. To know that, the page would have to be drawn.

/// Paler than this, as a part of what is there without it, and nobody can read it.
const PALEST: f64 = 0.05;
/// In `px`. Smaller, and nobody can read it.
const SMALLEST: f64 = 3.0;
/// How large the text of the page is.
const ORDINARY: f64 = 16.0;
/// How many functions of a colour can be in one another. What is deeper counts as not to be seen.
const DEEPEST: usize = 8;

/// How the text in an element looks. The numbers are parts of 1, but for the size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    /// Of all that is in it. Nothing further in can undo that.
    opacity: f64,
    /// Of this element alone.
    own_opacity: f64,
    colour: f64,
    shadow: f64,
    /// Of a background that is only where the letters are.
    behind: f64,
    size: f64,
}

/// What the page says for an element itself, before the note does.
#[derive(Clone, Copy, Default)]
pub(super) struct Own {
    pub(super) has_colour: bool,
    /// In `px`.
    pub(super) size: Option<f64>,
    /// Of the text around it.
    pub(super) factor: Option<f64>,
}

impl Look {
    pub(super) const PAGE: Self = Self {
        opacity: 1.0,
        own_opacity: 1.0,
        colour: 1.0,
        shadow: 0.0,
        behind: 0.0,
        size: ORDINARY,
    };

    /// Whether anything of the element is there to be seen, also a picture.
    pub(super) fn is_there(&self) -> bool {
        self.opacity >= PALEST
    }

    pub(super) fn has_colour(&self) -> bool {
        self.colour >= PALEST
    }

    pub(super) fn has_size(&self) -> bool {
        self.size >= SMALLEST
    }

    pub(super) fn shows_text(&self) -> bool {
        let strongest = self.colour.max(self.shadow).max(self.behind);
        self.opacity * strongest >= PALEST && self.has_size()
    }

    /// Of an element in this one.
    pub(super) fn inside(&self, own: Own, style: &str) -> Self {
        let size = own.size.unwrap_or(self.size * own.factor.unwrap_or(1.0));
        let mut look = Self {
            own_opacity: 1.0,
            colour: if own.has_colour { 1.0 } else { self.colour },
            size,
            ..*self
        };
        if style.is_empty() {
            return look;
        }
        let style = style.to_ascii_lowercase();
        let of = |names: &'static [&'static str]| last(&style, names);
        let size = of(&["font-size", "font"]).find_map(|(name, value)| match name {
            "font" => size_of_font(value, self.size),
            _ => size_of(only_word(value)?, self.size),
        });
        look.size = size.unwrap_or(look.size);
        let colour = of(&["color"]).find_map(|(_, it)| colour(only_word(it)?, self.colour, 0));
        look.colour = colour.unwrap_or(look.colour);
        let shadow = of(&["text-shadow"]).find_map(|(_, it)| shadow(it, self.shadow, look.colour));
        look.shadow = shadow.unwrap_or(look.shadow);
        let opacity = of(&["opacity"]).find_map(|(_, it)| match only_word(it)? {
            "inherit" => Some(self.own_opacity),
            "initial" | "unset" | "revert" | "revert-layer" => Some(1.0),
            number => part(number),
        });
        look.own_opacity = opacity.unwrap_or(1.0);
        look.opacity = self.opacity * look.own_opacity;
        if of(&["background"]).any(|(_, it)| words(it).any(|word| word == "text")) {
            let all = of(&["background", "background-color", "background-image"]);
            let strongest = all.map(|(_, it)| strongest(it, look.colour));
            look.behind = strongest.fold(look.behind, f64::max);
        }
        look
    }
}

/// Whether a style, or else the `width` or `height` of an image, leaves nothing of it to be seen.
pub(super) fn has_no_room(style: &str, width: Option<&str>, height: Option<&str>) -> bool {
    let style = style.to_ascii_lowercase();
    let of_style = |names| {
        last(&style, names).find_map(|(_, value)| {
            let word = only_word(value)?;
            match word.strip_suffix('%') {
                // Of a page that is a few hundred wide.
                Some(number) => Some(number.parse::<f64>().ok()? * 3.0),
                None => length(word, ORDINARY),
            }
        })
    };
    let of_attribute = |value: Option<&str>| {
        let value = value?.trim_start();
        let digits = value.trim_start_matches(|it: char| it.is_ascii_digit() || it == '.');
        value.get(..value.len() - digits.len())?.parse().ok()
    };
    let is_nothing = |size: Option<f64>| size.is_some_and(|it| it < SMALLEST);
    is_nothing(of_style(&["width", "inline-size"]).or_else(|| of_attribute(width)))
        || is_nothing(of_style(&["height", "block-size"]).or_else(|| of_attribute(height)))
        || is_nothing(of_style(&["max-width", "max-inline-size"]))
        || is_nothing(of_style(&["max-height", "max-block-size"]))
}

/// The declarations of these properties, and the one that counts most first.
fn last<'s>(
    style: &'s str,
    names: &'static [&'static str],
) -> impl Iterator<Item = (&'s str, &'s str)> {
    let all = move |important: bool| {
        // No value has a `;` in quotes, see `style.rs`.
        style.rsplit(';').filter_map(move |it| {
            let (name, value) = it.split_once(':')?;
            let name = name.trim();
            let (value, is_important) = match value.split_once('!') {
                Some((value, word)) if word.trim() == "important" => (value, true),
                Some(_) => return None,
                None => (value, false),
            };
            (names.contains(&name) && is_important == important).then_some((name, value.trim()))
        })
    };
    all(true).chain(all(false))
}

/// Split where this is, but not in brackets or in quotes.
fn split(text: &str, is_end: impl Fn(char) -> bool) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let all = rest?;
        let (mut depth, mut quote) = (0_usize, None);
        for (at, character) in all.char_indices() {
            match (quote, character) {
                (Some(open), _) if open == character => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(character),
                (None, '(') => depth += 1,
                (None, ')') => depth = depth.saturating_sub(1),
                (None, _) if depth == 0 && is_end(character) => {
                    let (before, behind) = all.split_at_checked(at)?;
                    rest = behind.get(character.len_utf8()..);
                    return Some(before);
                }
                _ => {}
            }
        }
        rest = None;
        Some(all)
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    split(text, |it| it.is_ascii_whitespace()).filter(|it| !it.is_empty())
}

fn only_word(text: &str) -> Option<&str> {
    let mut words = words(text);
    words.next().filter(|_| words.next().is_none())
}

/// As a part of 1.
fn part(text: &str) -> Option<f64> {
    let number = match text.strip_suffix('%') {
        Some(number) => number.parse::<f64>().ok()? / 100.0,
        None => text.parse().ok()?,
    };
    text.starts_with(|it: char| !it.is_ascii_alphabetic())
        .then_some(number.clamp(0.0, 1.0))
}

/// In `px`, for text of this size.
fn length(text: &str, size: f64) -> Option<f64> {
    let digits = text.trim_end_matches(|it: char| it.is_ascii_alphabetic());
    let number: f64 = digits.parse().ok()?;
    let unit = match text.get(digits.len()..)? {
        "" if number == 0.0 => 0.0,
        "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 9.6 / 2.54,
        "q" => 2.4 / 2.54,
        "rem" => ORDINARY,
        "em" => size,
        "ex" | "ch" => size / 2.0,
        "lh" => size * 1.5,
        _ => return None,
    };
    Some(number * unit)
}

fn size_of(word: &str, around: f64) -> Option<f64> {
    if let Some(number) = word.strip_suffix('%') {
        return Some(number.parse::<f64>().ok()? / 100.0 * around);
    }
    Some(match word {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" | "initial" => ORDINARY,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => around / 1.2,
        "larger" => around * 1.2,
        "inherit" | "unset" => around,
        _ => return length(word, around),
    })
}

/// Of the property that says all about the letters in one. The size and the name of a font have to be there.
fn size_of_font(value: &str, around: f64) -> Option<f64> {
    const BEFORE: [&str; 21] = [
        "bold",
        "bolder",
        "condensed",
        "expanded",
        "extra-condensed",
        "extra-expanded",
        "italic",
        "lighter",
        "normal",
        "oblique",
        "semi-condensed",
        "semi-expanded",
        "small-caps",
        "ultra-condensed",
        "ultra-expanded",
        "100",
        "200",
        "300",
        "400",
        "500",
        "600",
    ];
    const OF_THE_SYSTEM: [&str; 6] = [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ];
    if let Some(word) = only_word(value) {
        return match word {
            "inherit" | "unset" | "initial" => size_of(word, around),
            _ => OF_THE_SYSTEM.contains(&word).then_some(13.0),
        };
    }
    // Behind a `/` is the height of a line.
    let value = value.replace('/', " / ");
    let mut words = words(&value).peekable();
    let is_before = |word: &str| {
        let is_weight = word
            .parse::<f64>()
            .is_ok_and(|it| (1.0..=1000.0).contains(&it));
        BEFORE.contains(&word) || is_weight || word.ends_with("deg")
    };
    while words.next_if(|word| is_before(word)).is_some() {}
    let size = words
        .next()
        .filter(|word| !matches!(*word, "inherit" | "unset" | "initial"));
    let size = size_of(size?, around)?;
    if words.next_if_eq(&"/").is_some() {
        words.next()?;
    }
    words.next().map(|_| size)
}

/// How much of a colour is there, and none for what is no colour. `current` is that of the text.
fn colour(text: &str, current: f64, depth: usize) -> Option<f64> {
    if depth > DEEPEST {
        return Some(0.0);
    }
    if let Some(digits) = text.strip_prefix('#') {
        if !digits.bytes().all(|it| it.is_ascii_hexdigit()) {
            return None;
        }
        let number = u32::from_str_radix(digits, 16).ok()?;
        return match digits.len() {
            3 | 6 => Some(1.0),
            4 => Some(f64::from(number & 0xf) / 15.0),
            8 => Some(f64::from(number & 0xff) / 255.0),
            _ => None,
        };
    }
    let Some((name, inside)) = text.split_once('(') else {
        return match text {
            "transparent" => Some(0.0),
            "currentcolor" | "inherit" | "unset" | "revert" | "revert-layer" => Some(current),
            "initial" => Some(1.0),
            _ => is_name_of_colour(text).then_some(1.0),
        };
    };
    let inside = inside.strip_suffix(')')?;
    let inner = |it: &str| colour(it, current, depth + 1);
    match name {
        "rgb" | "rgba" | "hsl" | "hsla" => of_numbers(inside, 3, true, inner),
        "hwb" | "lab" | "lch" | "oklab" | "oklch" => of_numbers(inside, 3, false, inner),
        "color" => of_numbers(inside, 4, false, inner),
        "color-mix" => mixed(inside, inner),
        // Whoever copies may have seen either of them.
        "light-dark" => {
            let mut both = split(inside, |it| it == ',').map(|it| inner(only_word(it)?));
            let pair = (both.next()??, both.next()??);
            both.next().is_none().then_some(pair.0.min(pair.1))
        }
        "contrast-color" => inner(only_word(inside)?).map(|_| 1.0),
        _ => None,
    }
}

/// Of a colour with so many numbers, or words that stand for one.
fn of_numbers(
    inside: &str,
    count: usize,
    has_commas: bool,
    inner: impl Fn(&str) -> Option<f64>,
) -> Option<f64> {
    let numbers = split(inside, |it| it == ',').count();
    if numbers > 1 {
        let opacity = split(inside, |it| it == ',').nth(count);
        return match (has_commas, numbers) {
            (true, 3) => Some(1.0),
            (true, 4) => part(opacity?.trim()),
            _ => None,
        };
    }
    let mut parts = split(inside, |it| it == '/');
    let numbers = parts.next()?;
    let opacity = parts.next().map(only_word);
    if parts.next().is_some() {
        return None;
    }
    let mut all = words(numbers);
    let mut others = words(numbers).count();
    let mut origin = 1.0;
    if all.next() == Some("from") {
        origin = inner(all.next()?)?;
        others -= 2;
    }
    if others != count {
        return None;
    }
    match opacity {
        None | Some(Some("alpha")) => Some(origin),
        // It can also stand for another number of that colour, which can be a zero too.
        Some(Some(it)) => Some(part(it).unwrap_or(0.0)),
        Some(None) => None,
    }
}

/// Of several colours, each with how much there is of it.
fn mixed(inside: &str, inner: impl Fn(&str) -> Option<f64>) -> Option<f64> {
    let colours = || {
        let is_way = |it: &&str| words(it).next() == Some("in");
        split(inside, |it| it == ',').skip_while(is_way)
    };
    let share = |it: &str| words(it).find_map(|it| it.strip_suffix('%')?.parse::<f64>().ok());
    let count = colours().count();
    let said: f64 = colours().filter_map(share).sum();
    let without = colours().filter(|it| share(it).is_none()).count();
    let rest = (100.0 - said).max(0.0) / without.max(1) as f64;
    let sum = said
        + if without > 0 {
            rest * without as f64
        } else {
            0.0
        };
    if count < 2 || sum <= 0.0 {
        return None;
    }
    let mut all = 0.0;
    for one in colours() {
        let mut colour = words(one).filter(|it| !it.ends_with('%'));
        let opacity = inner(colour.next()?)?;
        if colour.next().is_some() {
            return None;
        }
        all += opacity * share(one).unwrap_or(rest) / sum;
    }
    // With less than all, the rest is nothing.
    Some(all * (sum / 100.0).min(1.0))
}

fn shadow(value: &str, around: f64, colour_of_text: f64) -> Option<f64> {
    match value {
        "none" | "initial" => return Some(0.0),
        "inherit" | "unset" | "revert" | "revert-layer" => return Some(around),
        _ => {}
    }
    let mut strongest = 0.0;
    for one in split(value, |it| it == ',') {
        let mut lengths = 0;
        let mut of_shadow = None;
        for word in words(one) {
            if length(word, ORDINARY).is_some() {
                lengths += 1;
            } else {
                of_shadow = Some(colour(word, colour_of_text, 0)?);
            }
        }
        if lengths < 2 {
            return None;
        }
        strongest = of_shadow.unwrap_or(colour_of_text).max(strongest);
    }
    Some(strongest)
}

/// Of all colours of a background.
fn strongest(value: &str, current: f64) -> f64 {
    let of_word = |word: &str| match word.split_once('(') {
        Some((name, inside)) if name.ends_with("gradient") => {
            let inside = inside.strip_suffix(')').unwrap_or(inside);
            let words = split(inside, |it| it == ',').flat_map(words);
            words
                .filter_map(|it| colour(it, current, 0))
                .fold(0.0, f64::max)
        }
        _ => colour(word, current, 0).unwrap_or(0.0),
    };
    let words = split(value, |it| it == ',').flat_map(words);
    words.map(of_word).fold(0.0, f64::max)
}

/// Those of CSS, and those of the system. In order.
const COLOURS: [&str; 167] = [
    "accentcolor",
    "accentcolortext",
    "activetext",
    "aliceblue",
    "antiquewhite",
    "aqua",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "black",
    "blanchedalmond",
    "blue",
    "blueviolet",
    "brown",
    "burlywood",
    "buttonborder",
    "buttonface",
    "buttontext",
    "cadetblue",
    "canvas",
    "canvastext",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "field",
    "fieldtext",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "gray",
    "graytext",
    "green",
    "greenyellow",
    "grey",
    "highlight",
    "highlighttext",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "lime",
    "limegreen",
    "linen",
    "linktext",
    "magenta",
    "mark",
    "marktext",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "navy",
    "oldlace",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "rebeccapurple",
    "red",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "selecteditem",
    "selecteditemtext",
    "sienna",
    "silver",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "visitedtext",
    "wheat",
    "white",
    "whitesmoke",
    "yellow",
    "yellowgreen",
];

fn is_name_of_colour(word: &str) -> bool {
    COLOURS.binary_search(&word).is_ok()
}
