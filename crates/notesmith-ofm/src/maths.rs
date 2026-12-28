//! Which letters a formula has when it is drawn. That says the direction of a cell, by captures that are not in the corpus yet.

/// Commands that draw nothing that Unicode calls a letter, such as `\frac` and `\infty`. All others are taken for one that does, as
/// `\alpha` and `\sin` do. So does one that MathJax does not know, because it shows its name. In the order of their bytes.
const WITHOUT_LETTERS: [&str; 294] = [
    "Big",
    "Bigg",
    "Box",
    "Diamond",
    "Downarrow",
    "Leftarrow",
    "Leftrightarrow",
    "Longrightarrow",
    "Rightarrow",
    "S",
    "Uparrow",
    "Vert",
    "acute",
    "amalg",
    "angle",
    "approx",
    "array",
    "ast",
    "asymp",
    "atop",
    "backprime",
    "backslash",
    "bar",
    "because",
    "bf",
    "big",
    "bigcap",
    "bigcirc",
    "bigcup",
    "bigg",
    "bigl",
    "bigodot",
    "bigoplus",
    "bigotimes",
    "bigr",
    "bigsqcup",
    "biguplus",
    "bigvee",
    "bigwedge",
    "binom",
    "blacksquare",
    "boldsymbol",
    "bot",
    "bowtie",
    "boxed",
    "breve",
    "bullet",
    "cal",
    "cancel",
    "cap",
    "cases",
    "cdot",
    "cdots",
    "ce",
    "cfrac",
    "checkmark",
    "choose",
    "circ",
    "circledR",
    "clubsuit",
    "colon",
    "coloneqq",
    "complement",
    "cong",
    "coprod",
    "cr",
    "cup",
    "dagger",
    "dashv",
    "dbinom",
    "ddagger",
    "ddot",
    "ddots",
    "degree",
    "dfrac",
    "diamond",
    "diamondsuit",
    "displaystyle",
    "div",
    "dot",
    "doteq",
    "dots",
    "downarrow",
    "emptyset",
    "enspace",
    "equiv",
    "exists",
    "fbox",
    "flat",
    "forall",
    "frac",
    "frown",
    "ge",
    "geq",
    "geqslant",
    "gets",
    "gg",
    "grave",
    "gtrsim",
    "hbox",
    "heartsuit",
    "hline",
    "hookleftarrow",
    "hookrightarrow",
    "hphantom",
    "iff",
    "iiint",
    "iint",
    "impliedby",
    "implies",
    "in",
    "infty",
    "int",
    "it",
    "lVert",
    "land",
    "langle",
    "lbrace",
    "lbrack",
    "lceil",
    "ldots",
    "le",
    "leadsto",
    "left",
    "leftarrow",
    "leftharpoondown",
    "leftrightarrow",
    "leq",
    "leqslant",
    "lesssim",
    "lfloor",
    "limits",
    "ll",
    "llap",
    "lnot",
    "longleftarrow",
    "longmapsto",
    "longrightarrow",
    "lor",
    "lvert",
    "mapsto",
    "mathbb",
    "mathbf",
    "mathbin",
    "mathcal",
    "mathclose",
    "mathfrak",
    "mathit",
    "mathllap",
    "mathop",
    "mathopen",
    "mathord",
    "mathpunct",
    "mathrel",
    "mathring",
    "mathrm",
    "mathscr",
    "mathsf",
    "mathstrut",
    "mathtt",
    "matrix",
    "mbox",
    "mho",
    "mid",
    "models",
    "mp",
    "nabla",
    "natural",
    "ne",
    "nearrow",
    "neg",
    "negthinspace",
    "neq",
    "nexists",
    "ngeq",
    "ni",
    "nleq",
    "nmid",
    "nolimits",
    "nonumber",
    "not",
    "notag",
    "notin",
    "nwarrow",
    "odot",
    "oint",
    "ominus",
    "operatorname",
    "oplus",
    "oslash",
    "otimes",
    "over",
    "overbrace",
    "overleftarrow",
    "overline",
    "overrightarrow",
    "overset",
    "parallel",
    "partial",
    "perp",
    "phantom",
    "pm",
    "pmatrix",
    "pmb",
    "prec",
    "preceq",
    "prime",
    "prod",
    "propto",
    "qquad",
    "quad",
    "rVert",
    "rangle",
    "rbrace",
    "rbrack",
    "rceil",
    "rfloor",
    "right",
    "rightarrow",
    "rightharpoonup",
    "rightleftharpoons",
    "rlap",
    "rm",
    "rvert",
    "scriptscriptstyle",
    "scriptstyle",
    "searrow",
    "setminus",
    "sf",
    "sharp",
    "sim",
    "simeq",
    "smash",
    "smile",
    "space",
    "spadesuit",
    "sqcap",
    "sqcup",
    "sqrt",
    "sqsubseteq",
    "sqsupseteq",
    "square",
    "stackrel",
    "star",
    "strut",
    "subset",
    "subseteq",
    "subsetneq",
    "substack",
    "succ",
    "succeq",
    "sum",
    "supset",
    "supseteq",
    "supsetneq",
    "surd",
    "swarrow",
    "tbinom",
    "text",
    "textbf",
    "textit",
    "textrm",
    "textstyle",
    "tfrac",
    "therefore",
    "thinspace",
    "tilde",
    "times",
    "to",
    "top",
    "triangle",
    "triangleq",
    "tt",
    "twoheadrightarrow",
    "underbrace",
    "underline",
    "underset",
    "uparrow",
    "updownarrow",
    "uplus",
    "varnothing",
    "vdash",
    "vdots",
    "vec",
    "vee",
    "vert",
    "vphantom",
    "wedge",
    "widetilde",
    "wp",
    "wr",
    "xleftarrow",
    "xrightarrow",
    "yen",
];

/// What comes in braces right behind these is not drawn, or how many of them.
const WITH_NAMES: [(&str, usize); 15] = [
    ("begin", 1),
    ("class", 1),
    ("color", 1),
    ("cssId", 1),
    ("end", 1),
    ("eqref", 1),
    ("href", 1),
    ("hspace", 1),
    ("label", 1),
    ("ref", 1),
    ("rule", 2),
    ("style", 1),
    ("tag", 1),
    ("textcolor", 1),
    ("vspace", 1),
];

/// And right behind these is a length without braces.
const WITH_LENGTH: [&str; 4] = ["hskip", "kern", "mkern", "mskip"];

/// Whether the first letter that is drawn is from right to left, if there is one. `is_from_right` says that of a text. The LaTeX is
/// escaped as on the page, so that each `&` starts a character reference. One with a mistake is shown as it stands, but only
/// braces without another one are seen here.
pub(crate) fn direction(latex: &str, is_from_right: impl Fn(char) -> Option<bool>) -> Option<bool> {
    let is_drawn = has_pairs(latex);
    let mut rest = latex;
    while let Some(character) = rest.chars().next() {
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
        match character {
            '&' => rest = behind(rest, ';'),
            '%' if is_drawn => rest = behind(rest, '\n'),
            '\\' if is_drawn => {
                let end = rest.find(|it: char| !it.is_ascii_alphabetic());
                let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
                rest = after;
                if name.is_empty() {
                    // Such as `\%`.
                    rest = rest.strip_prefix(['%', '\\']).unwrap_or(rest);
                } else if let Some((_, count)) = WITH_NAMES.iter().find(|it| it.0 == name) {
                    let table = rest.starts_with("{array}");
                    for _ in 0..count + usize::from(name == "begin" && table) {
                        rest = behind_braces(rest);
                    }
                } else if WITH_LENGTH.contains(&name) {
                    rest = rest.trim_start_matches([' ', '-', '.', ',']);
                    rest = rest.trim_start_matches(|it: char| it.is_ascii_digit() || it == '.');
                    rest = rest.trim_start_matches(' ');
                    rest = rest.get(2..).unwrap_or_default();
                } else if WITHOUT_LETTERS.binary_search(&name).is_err() {
                    return Some(false);
                }
            }
            _ => {
                if let Some(found) = is_from_right(character) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn behind(text: &str, end: char) -> &str {
    text.split_once(end).map_or("", |(_, rest)| rest)
}

/// Up to the brace that ends what starts here.
fn behind_braces(text: &str) -> &str {
    let Some(inside) = text.trim_start_matches(' ').strip_prefix('{') else {
        return text;
    };
    let mut depth = 1_usize;
    for (at, byte) in braces(inside) {
        depth = if byte == b'{' { depth + 1 } else { depth - 1 };
        if depth == 0 {
            return inside.get(at + 1..).unwrap_or_default();
        }
    }
    ""
}

/// Whether each brace has another one.
fn has_pairs(latex: &str) -> bool {
    let mut depth = 0_usize;
    for (_, byte) in braces(latex) {
        let next = if byte == b'{' {
            depth.checked_add(1)
        } else {
            depth.checked_sub(1)
        };
        let Some(next) = next else {
            return false;
        };
        depth = next;
    }
    depth == 0
}

/// Those that are not behind a backslash.
fn braces(latex: &str) -> impl Iterator<Item = (usize, u8)> + '_ {
    let mut is_escaped = false;
    latex.bytes().enumerate().filter(move |(_, byte)| {
        let is_brace = !is_escaped && matches!(byte, b'{' | b'}');
        is_escaped = !is_escaped && *byte == b'\\';
        is_brace
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_in_order() {
        assert!(WITHOUT_LETTERS.is_sorted());
    }
}
