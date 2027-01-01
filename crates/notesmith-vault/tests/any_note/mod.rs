//! Notes for the random tests of all crates that write notes. Not all of them use all of it.
#![allow(dead_code)]

/// The same numbers each time.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    pub fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.roll(of.len())]
    }

    /// With any line ending instead of each `\n`.
    pub fn ends(&mut self, text: &str) -> String {
        let parts = text.split_inclusive('\n').map(|line| match self.roll(2) {
            0 => line.replace('\n', "\r\n"),
            _ => line.to_string(),
        });
        parts.collect()
    }
}

/// A note with all that a save must not touch.
pub struct AnyNote {
    /// The first fence and the properties. What is in `«»` is there only after a save that sets dates, and `¤` is a date.
    top: String,
    /// The second fence and the text.
    below: String,
    /// How a new line of the properties ends.
    pub end: &'static str,
}

impl AnyNote {
    /// The note also has these properties, each somewhere, and its text begins with `start`.
    pub fn new(dice: &mut Dice, own: &[&str], start: &str) -> Self {
        let entries = [
            "# comment\n",
            "\n",
            "   \n",
            "# updated: no\n",
            "KEY: 1\n",
            "KEY:   'a'  \n",
            "KEY: \"a # b\" # c\n",
            "KEY:\n",
            "KEY: [a,\n  b]\n",
            "KEY:\n  - a\n  -   b # c\n",
            "KEY:\n- updated: 1\n",
            "KEY: |\n  updated: 2\n\n    x  \n",
            "KEY: >+\n  a\n\n\n",
            "KEY:\n  updated: 1\n  b: {c: d}\n",
            "KEY: a\n  b\n",
            "KEY: 'a\n\n  b'\n",
            "'KEY': 😀 ü\t\n",
            "KEY : 2024-01-01\n",
            "KEY: 9007199254740993 # n\n",
            "KEY: &KEY x\n",
            "KEY: !t x\n",
        ];
        let bodies = [
            "text\n",
            "hard  \nbreak\\\n",
            "\t- [ ] tab\t\n",
            "\n\n\n",
            "```\ncode   \n\n```\n",
            "---\n",
            "updated: 1\n",
            "\u{a0} \n",
            "lone\rcr\n",
            "> q  \n",
            "%%c%%",
            "x",
        ];
        let mut lines: Vec<String> = (0..=dice.roll(6))
            .map(|index| dice.one(&entries).replace("KEY", &format!("k{index}")))
            .collect();
        for one in own {
            lines.insert(dice.roll(lines.len() + 1), one.to_string());
        }
        let has_created = dice.roll(2) > 0;
        if has_created {
            let created = dice.one(&[
                "created: 2020-01-01  # c\n",
                "created: [a]\n",
                "created:\n  a: 1\n",
            ]);
            lines.insert(dice.roll(lines.len() + 1), created.to_string());
        }
        let has_updated = dice.roll(3) > 0;
        if has_updated {
            let quote = dice.one(&["", "'", "\""]);
            let rest = dice.one(&["", "", " ", "  # c", "\t"]);
            let line = format!("updated: {quote}¤{quote}{rest}\n");
            lines.insert(dice.roll(lines.len() + 1), line);
        }

        // At the end, a new line below would add an empty one to this text. So such a note gets no dates.
        let last = lines.iter().rfind(|line| !line.trim().is_empty());
        if last.is_some_and(|line| line.contains(">+")) {
            lines.push("last: 1\n".to_string());
        }

        let mut top = dice.one(&["", "", "", "\u{feff}"]).to_string() + &dice.ends("---\n");
        for line in lines {
            top += &dice.ends(&line);
        }
        let end = if top.ends_with("\r\n") { "\r\n" } else { "\n" };
        if !has_created {
            top += &format!("«created: ¤{end}»");
        }
        if !has_updated {
            top += &format!("«updated: ¤{end}»");
        }
        let mut below = dice.ends("---\n") + &dice.ends(start);
        for _ in 0..dice.roll(5) {
            let part = dice.one(&bodies);
            below += &dice.ends(part);
        }
        Self { top, below, end }
    }

    fn top_before(&self) -> String {
        let parts = self.top.split('«').enumerate().map(|(at, part)| match at {
            0 => part,
            _ => part.split_once('»').unwrap().1,
        });
        parts.collect::<String>().replace('¤', "2020-01-01")
    }

    pub fn text(&self) -> String {
        self.top_before() + &self.below
    }

    /// After a save at this time.
    pub fn saved(&self, time: &str) -> String {
        self.top.replace(['«', '»'], "").replace('¤', time) + &self.below
    }

    /// With new properties, each in a line of its own, and no dates.
    pub fn with(&self, lines: &[&str]) -> String {
        let lines = lines.iter().map(|line| format!("{line}{}", self.end));
        self.top_before() + &lines.collect::<String>() + &self.below
    }

    /// Whether a byte order mark hides the properties from those writers that only look for a fence.
    pub fn has_mark(&self) -> bool {
        self.top.starts_with('\u{feff}')
    }

    /// The index does not know tags of YAML either.
    pub fn is_read_by_all(&self) -> bool {
        !self.has_mark() && !self.top.contains("!t")
    }
}
