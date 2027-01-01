//! How much of a colour is there, for [`Look`](super::look::Look). Which colour it is does not matter.

use super::css::{Said, between_commas, function, is_angle, number, part, tokens};

/// How many functions of a colour can be in one another. What is deeper counts as not to be seen.
const DEEPEST: usize = 8;

/// As a part of 1. A colour can be made from that of the text, which can be another one further in: then `of_text` of that is in it too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Colour {
    fixed: f64,
    of_text: f64,
}

impl Colour {
    pub(super) const NONE: Self = Self::of(0.0);
    pub(super) const TEXT: Self = Self {
        fixed: 0.0,
        of_text: 1.0,
    };

    const fn of(fixed: f64) -> Self {
        Self {
            fixed,
            of_text: 0.0,
        }
    }

    /// How much of it there is with a text that has so much of its colour.
    pub(super) fn with(self, text: f64) -> f64 {
        self.fixed + self.of_text * text
    }

    fn lesser(self, other: Self) -> Self {
        Self {
            fixed: self.fixed.min(other.fixed),
            of_text: self.of_text.min(other.of_text),
        }
    }
}

/// Of a whole value or a part of one.
pub(super) fn colour(token: &str) -> Said<Colour> {
    at_depth(token, 0)
}

fn at_depth(token: &str, depth: usize) -> Said<Colour> {
    if depth > DEEPEST {
        return Some((Colour::NONE, false));
    }
    let sure = |fixed| Some((Colour::of(fixed), true));
    if let Some(digits) = token.strip_prefix('#') {
        let number = u32::from_str_radix(digits, 16).ok()?;
        return match digits.len() {
            _ if digits.starts_with('+') => None,
            3 | 6 => sure(1.0),
            4 => sure(f64::from(number & 0xf) / 15.0),
            8 => sure(f64::from(number & 0xff) / 255.0),
            _ => None,
        };
    }
    let Some((name, inside)) = function(token) else {
        return match token {
            "transparent" => sure(0.0),
            "currentcolor" => Some((Colour::TEXT, true)),
            _ if COLOURS.binary_search(&token).is_ok() => sure(1.0),
            _ => OF_SOME_BROWSERS
                .contains(&token)
                .then_some((Colour::of(1.0), false)),
        };
    };
    match name {
        "color-mix" => mixed(inside, depth + 1),
        // Whoever copies may have seen either of them.
        "light-dark" => {
            let mut both = between_commas(inside).map(|it| of_all(it, depth + 1));
            let (one, other) = (both.next()??, both.next()??);
            both.next().is_none().then_some(())?;
            Some((one.0.lesser(other.0), one.1 && other.1))
        }
        "contrast-color" => {
            let (_, is_sure) = of_all(inside, depth + 1)?;
            Some((Colour::of(1.0), is_sure))
        }
        _ => of_numbers(name, inside, depth + 1),
    }
}

/// If the text is only a colour.
fn of_all(text: &str, depth: usize) -> Said<Colour> {
    let mut all = tokens(text);
    let token = all.next().filter(|_| all.next().is_none())?;
    at_depth(token, depth)
}

/// The letters for the numbers of another colour, and which of them is an angle.
fn letters(name: &str) -> Option<([&'static str; 3], usize)> {
    const NO_ANGLE: usize = 3;
    Some(match name {
        "rgb" | "rgba" => (["r", "g", "b"], NO_ANGLE),
        "hsl" | "hsla" => (["h", "s", "l"], 0),
        "hwb" => (["h", "w", "b"], 0),
        "lab" | "oklab" => (["l", "a", "b"], NO_ANGLE),
        "lch" | "oklch" => (["l", "c", "h"], 2),
        "srgb" | "srgb-linear" | "display-p3" | "display-p3-linear" | "a98-rgb"
        | "prophoto-rgb" | "rec2020" => (["r", "g", "b"], NO_ANGLE),
        "xyz" | "xyz-d50" | "xyz-d65" => (["x", "y", "z"], NO_ANGLE),
        _ => return None,
    })
}

/// Of a colour with three numbers, or words that stand for one.
fn of_numbers(name: &str, inside: &str, depth: usize) -> Said<Colour> {
    if between_commas(inside).nth(1).is_some() {
        return with_commas(name, inside);
    }
    let mut all = tokens(inside).peekable();
    let origin = match all.next_if_eq(&"from") {
        Some(_) => Some(at_depth(all.next()?, depth)?),
        None => None,
    };
    let name = if name == "color" { all.next()? } else { name };
    let (letters, angle) = letters(name)?;
    let is_letter = |it: &str| origin.is_some() && (it == "alpha" || letters.contains(&it));
    for at in 0..3 {
        let token = all.next()?;
        let is_number = match number(token) {
            Some((_, "")) => true,
            Some((_, "%")) => at != angle,
            Some(_) => at == angle && is_angle(token),
            None => token == "none" || is_letter(token),
        };
        is_number.then_some(())?;
    }
    let (origin, is_sure) = origin.unwrap_or((Colour::of(1.0), true));
    let colour = match (all.next(), all.next()) {
        (None, _) | (Some("/"), Some("alpha")) => origin,
        (Some("/"), Some(it)) => match part(it) {
            Some(part) => Colour::of(part),
            // It can also stand for another number of that colour, which can be a zero too.
            None if it == "none" || is_letter(it) => Colour::NONE,
            None => return None,
        },
        _ => return None,
    };
    all.next().is_none().then_some((colour, is_sure))
}

/// As it was written once, which only the first ones can be.
fn with_commas(name: &str, inside: &str) -> Said<Colour> {
    let is_hsl = match name {
        "rgb" | "rgba" => false,
        "hsl" | "hsla" => true,
        _ => return None,
    };
    let mut opacity = 1.0;
    let mut unit = None;
    let mut count = 0;
    for (at, one) in between_commas(inside).enumerate() {
        let mut all = tokens(one);
        let token = all.next().filter(|_| all.next().is_none())?;
        let (_, its) = number(token)?;
        match at {
            0 if is_hsl => (its.is_empty() || is_angle(token)).then_some(())?,
            0..=2 => {
                let expected = *unit.get_or_insert(if is_hsl { "%" } else { its });
                (its == expected && matches!(its, "" | "%")).then_some(())?;
            }
            3 => opacity = part(token)?,
            _ => return None,
        }
        count = at;
    }
    (count >= 2).then_some((Colour::of(opacity), true))
}

const ROUND: [&str; 4] = ["hsl", "hwb", "lch", "oklch"];
const NOT_ROUND: [&str; 11] = [
    "srgb",
    "srgb-linear",
    "display-p3",
    "a98-rgb",
    "prophoto-rgb",
    "rec2020",
    "lab",
    "oklab",
    "xyz",
    "xyz-d50",
    "xyz-d65",
];

/// Whether these say in which numbers two colours are mixed.
pub(super) fn is_way(text: &str) -> bool {
    let mut all = tokens(text);
    if all.next() != Some("in") {
        return false;
    }
    let space = all.next().unwrap_or_default();
    let is_round = ROUND.contains(&space);
    match (all.next(), all.next()) {
        (None, _) => is_round || NOT_ROUND.contains(&space),
        (Some("shorter" | "longer" | "increasing" | "decreasing"), Some("hue")) => {
            is_round && all.next().is_none()
        }
        _ => false,
    }
}

/// Of several colours, each with how much there is of it.
fn mixed(inside: &str, depth: usize) -> Said<Colour> {
    let is_named = between_commas(inside).next().is_some_and(is_way);
    let colours = || between_commas(inside).skip(usize::from(is_named));
    // Browsers know no more or fewer than two yet.
    let mut is_sure = colours().nth(1).is_some() && colours().nth(2).is_none();
    let (mut said, mut without) = (0.0, 0.0);
    for one in colours() {
        match share(one)?.0 {
            Some(share) => said += share,
            None => without += 1.0,
        }
    }
    let rest = (100.0 - said).max(0.0) / f64::max(without, 1.0);
    let sum = said + rest * without;
    if sum <= 0.0 {
        return None;
    }
    let mut all = Colour::NONE;
    for one in colours() {
        let (share, colour) = share(one)?;
        let (colour, is_known) = at_depth(colour, depth)?;
        is_sure &= is_known;
        let share = share.unwrap_or(rest) / sum;
        all.fixed += colour.fixed * share;
        all.of_text += colour.of_text * share;
    }
    // With less than all, the rest is nothing.
    let of_all = (sum / 100.0).min(1.0);
    all.fixed *= of_all;
    all.of_text *= of_all;
    Some((all, is_sure))
}

/// A colour, and behind or before it how much of it, in `%`.
fn share(text: &str) -> Option<(Option<f64>, &str)> {
    let of = |token: &str| match number(token)? {
        (number, "%") if number <= 100.0 => Some(number),
        _ => None,
    };
    let mut all = tokens(text);
    let first = all.next()?;
    let second = all.next();
    all.next().is_none().then_some(())?;
    match second {
        None => Some((None, first)),
        Some(second) => match of(first) {
            Some(share) => Some((Some(share), second)),
            None => Some((Some(of(second)?), first)),
        },
    }
}

/// How strong a gradient is on the whole, and where it is strongest. Nothing if it is none.
pub(super) fn gradient(token: &str, text: f64) -> Said<(f64, f64)> {
    let (name, inside) = function(token)?;
    let kind = name.strip_prefix("repeating-").unwrap_or(name);
    let is_round = kind == "conic-gradient";
    (is_round || matches!(kind, "linear-gradient" | "radial-gradient")).then_some(())?;
    let is_place = |it: &str| match number(it) {
        Some((_, "%")) => true,
        Some((number, unit)) if is_round => number == 0.0 && unit.is_empty() || is_angle(it),
        Some((number, unit)) => (number == 0.0 || !unit.is_empty()) && !is_angle(it),
        None => false,
    };
    let (mut sum, mut weakest, mut strongest, mut count) = (0.0, 1.0_f64, 0.0_f64, 0.0);
    let (mut is_sure, mut has_places, mut is_after_colour) = (true, false, false);
    for (at, one) in between_commas(inside).enumerate() {
        let mut all = tokens(one).peekable();
        let before = std::iter::from_fn(|| all.next_if(|it| is_place(it))).count();
        let found = all.next().map(colour);
        let behind = std::iter::from_fn(|| all.next_if(|it| is_place(it))).count();
        let is_whole = all.next().is_none() && before.min(behind) == 0 && before + behind <= 2;
        match found {
            Some(Some((colour, is_known))) if is_whole => {
                is_sure &= is_known;
                sum += colour.with(text);
                weakest = weakest.min(colour.with(text));
                strongest = strongest.max(colour.with(text));
                count += 1.0;
                is_after_colour = true;
            }
            _ if at == 0 => {
                is_sure = is_direction(kind, one);
                continue;
            }
            // Where the middle between two colours is.
            None if before == 1 && is_after_colour => is_after_colour = false,
            _ => return None,
        }
        has_places |= before + behind > 0;
    }
    (count > 0.0 && is_after_colour).then_some(())?;
    // With places, any of them can be nearly all of it.
    let strength = if has_places { weakest } else { sum / count };
    Some(((strength, strongest), is_sure))
}

/// Whether what is before the colours of a gradient is surely right.
fn is_direction(kind: &str, text: &str) -> bool {
    const SIDES: [&str; 5] = ["left", "right", "top", "bottom", "center"];
    if is_way(text) {
        return true;
    }
    let mut all = tokens(text);
    let first = all.next().unwrap_or_default();
    let (second, third) = (all.next(), all.next());
    let is_across = |it: &str| matches!(it, "left" | "right");
    let is_along = |it: &str| matches!(it, "top" | "bottom");
    let is_whole = all.next().is_none();
    is_whole
        && match kind {
            "linear-gradient" => match (first, second, third) {
                ("to", Some(it), None) => is_across(it) || is_along(it),
                ("to", Some(one), Some(other)) => {
                    is_across(one) && is_along(other) || is_along(one) && is_across(other)
                }
                (it, None, None) => is_angle(it),
                _ => false,
            },
            "radial-gradient" => {
                let is_shape = |it: &str| matches!(it, "circle" | "ellipse");
                match (first, second, third) {
                    ("at", Some(it), None) => SIDES.contains(&it),
                    (it, None, None) => is_shape(it),
                    (it, Some("at"), Some(place)) => is_shape(it) && SIDES.contains(&place),
                    _ => false,
                }
            }
            _ => match (first, second, third) {
                ("from", Some(it), None) => is_angle(it),
                ("at", Some(it), None) => SIDES.contains(&it),
                _ => false,
            },
        }
}

/// Those of CSS, and those of the system. In order.
const COLOURS: [&str; 188] = [
    "activeborder",
    "activecaption",
    "activetext",
    "aliceblue",
    "antiquewhite",
    "appworkspace",
    "aqua",
    "aquamarine",
    "azure",
    "background",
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
    "buttonhighlight",
    "buttonshadow",
    "buttontext",
    "cadetblue",
    "canvas",
    "canvastext",
    "captiontext",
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
    "inactiveborder",
    "inactivecaption",
    "inactivecaptiontext",
    "indianred",
    "indigo",
    "infobackground",
    "infotext",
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
    "menu",
    "menutext",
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
    "scrollbar",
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
    "threeddarkshadow",
    "threedface",
    "threedhighlight",
    "threedlightshadow",
    "threedshadow",
    "tomato",
    "turquoise",
    "violet",
    "visitedtext",
    "wheat",
    "white",
    "whitesmoke",
    "window",
    "windowframe",
    "windowtext",
    "yellow",
    "yellowgreen",
];

/// New ones of the system.
const OF_SOME_BROWSERS: [&str; 2] = ["accentcolor", "accentcolortext"];
