//! What is in a table, but in no cell and no caption of it, a browser puts before the table, but for white space. Here it is written there, so
//! that a browser has nothing to move, and all that reads the page has the order that the reader sees.
//!
//! This reads a page as the cleaner writes it: each end tag belongs to the last start tag that has none yet, and in texts and values `<` and
//! `>` are escaped. A text that moves is between [`START`] and [`END`], because only the cleaner knows that of white space. These stay on the page.
//!
//! **Some of it stays in the table**, and a browser moves it: what would end something around the table if it were before it. No page can say
//! `<h1><h1>`, but a browser has that of `<h1><table><h1>`. All behind it in the same table stays too, or it would come before it.

use crate::Refusal;
use crate::clean::is_space;
use crate::html::Html;
use crate::open::{Element, stops_items};
use crate::source::offset;

/// An element without a name, which no page of a note can have, and no browser gets.
pub(crate) const START: &str = "<>";
pub(crate) const END: &str = "</>";

/// No other one.
const NONE: u32 = u32::MAX;

/// Things that move, one right behind the other. If it is empty, it stays.
struct Move {
    start: u32,
    end: u32,
    /// What moves out of the same table behind it.
    next: u32,
}

/// Something that is open.
struct Level {
    /// None for a text.
    element: Option<&'static Element>,
    start: u32,
    /// The [`Move`] that it is.
    is: u32,
    /// Of a table, the last one out of it.
    last: u32,
    /// Of a table: what comes now does not move.
    stays: bool,
}

impl Level {
    fn is_table(&self) -> bool {
        self.element.is_some_and(|it| it.name == "table")
    }

    /// A table or a part of it, but no cell and no caption.
    fn is_beside_cells(&self) -> bool {
        self.element
            .is_some_and(|it| it.is_part() && (!it.is_scope() || it.name == "table"))
    }
}

#[derive(Default)]
struct Moves {
    open: Vec<Level>,
    /// In the order of their starts.
    all: Vec<Move>,
    /// Where a table starts that something moves out of, and the first of that.
    tables: Vec<(u32, u32)>,
    is_embedded: bool,
    /// Something stays in a table that a browser moves.
    is_held: bool,
}

impl Moves {
    fn table(&self) -> Option<usize> {
        self.open.iter().rposition(Level::is_table)
    }

    /// The table that this element cannot leave, because it would end something around it. As [`crate::open::Elements`] has it.
    fn holds(&self, element: &Element) -> Option<usize> {
        let is_item = matches!(element.name, "li" | "dd" | "dt");
        let is_of_ruby = matches!(element.name, "rp" | "rt");
        // These end only what is right around them.
        let is_near = element.is_heading() || matches!(element.name, "option" | "optgroup");
        if !is_item && !is_of_ruby && !is_near && element.name != "button" {
            return None;
        }
        let mut table = None;
        let mut is_first = true;
        for (at, level) in self.open.iter().enumerate().rev() {
            // It leaves a table that it is right in, and is in what is around that then.
            if level.is_beside_cells() {
                if level.is_table() {
                    table = table.or(Some(at));
                }
                continue;
            }
            let Some(around) = level.element else {
                continue;
            };
            // One of a `ruby` ends what is right around it, if a `ruby` is around that.
            if is_of_ruby && std::mem::take(&mut is_first) {
                let implied = ["rp", "rt", "p", "li", "dd", "dt", "option", "optgroup"];
                if !implied.contains(&around.name) {
                    return None;
                }
                continue;
            }
            let ends = match element.name {
                "li" => around.name == "li",
                "dd" | "dt" => matches!(around.name, "dd" | "dt"),
                "button" => around.name == "button",
                "option" | "optgroup" => around.name == "option",
                "rp" | "rt" => around.name == "ruby",
                _ => around.is_heading(),
            };
            if ends {
                return table;
            }
            let stops = if is_item {
                stops_items(around)
            } else {
                is_near || around.is_scope()
            };
            if stops {
                return None;
            }
        }
        // What an embedded note is in can be an item or a `ruby`.
        table.filter(|_| self.is_embedded && (is_item || is_of_ruby && !is_first))
    }

    /// Something starts there.
    fn start(&mut self, element: Option<&'static Element>, start: u32) -> Result<(), Refusal> {
        let held = element.and_then(|it| self.holds(it));
        if let Some(table) = held.and_then(|at| self.open.get_mut(at)) {
            table.stays = true;
            self.is_held = true;
        }
        let is_beside = self.open.last().is_some_and(Level::is_beside_cells);
        let leaves = is_beside && !element.is_some_and(Element::is_part);
        let table = self.table().filter(|_| leaves);
        let table = table.and_then(|at| self.open.get(at));
        let mut is = NONE;
        if let Some(table) = table.filter(|it| !it.stays) {
            let last = self.all.get(table.last as usize);
            is = if last.is_some_and(|it| it.end == start) {
                table.last
            } else {
                self.all.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                self.all.push(Move {
                    start,
                    end: start,
                    next: NONE,
                });
                offset(self.all.len() - 1)
            };
        }
        self.open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        self.open.push(Level {
            element,
            start,
            is,
            last: NONE,
            stays: false,
        });
        Ok(())
    }

    /// The last one ends there.
    fn end(&mut self, end: u32) -> Result<(), Refusal> {
        let Some(Level { is, .. }) = self.open.pop().filter(|it| it.is != NONE) else {
            return Ok(());
        };
        let table = self.table().and_then(|at| self.open.get_mut(at));
        let Some(table) = table.filter(|it| !it.stays) else {
            return Ok(());
        };
        if let Some(it) = self.all.get_mut(is as usize) {
            it.end = end;
        }
        if table.last == is {
            return Ok(());
        }
        if let Some(last) = self.all.get_mut(table.last as usize) {
            last.next = is;
        } else {
            self.tables
                .try_reserve(1)
                .map_err(|_| Refusal::OutOfMemory)?;
            self.tables.push((table.start, is));
        }
        table.last = is;
        Ok(())
    }

    fn read(&mut self, page: &str) -> Result<(), Refusal> {
        let mut at = 0;
        while let Some(length) = page.get(at..).and_then(|rest| rest.find('<')) {
            let start = at + length;
            // Of an embedded note, behind something that stayed there. What is around it can let that go.
            let text = page.get(at..start).unwrap_or_default();
            let is_beside = self.open.last().is_some_and(Level::is_beside_cells);
            if is_beside && !text.trim_matches(is_space).is_empty() {
                self.start(None, offset(at))?;
                self.end(offset(start))?;
            }
            let rest = page.get(start..).unwrap_or_default();
            let is_icon = rest.starts_with("<svg");
            let end = if is_icon { "</svg>" } else { ">" };
            let Some(length) = rest.find(end) else {
                break;
            };
            at = start + length + end.len();
            let tag = rest.get(1..length).unwrap_or_default();
            let name = tag.trim_start_matches('/').split([' ', '\t']).next();
            let name = name.unwrap_or_default();
            let element = Element::find(name);
            if element.is_none() && !is_icon && !name.is_empty() {
                continue;
            }
            if tag.starts_with('/') {
                self.end(offset(at))?;
                continue;
            }
            self.start(element, offset(start))?;
            if is_icon || element.is_some_and(Element::is_void) {
                self.end(offset(at))?;
            }
        }
        Ok(())
    }
}

/// A part of the page that is written.
struct Part {
    at: usize,
    end: usize,
    /// All that starts before that is done.
    done: usize,
    /// The [`Move`] behind it.
    next: u32,
}

/// The page with all of that before its table, and whether something of it stays there. `is_embedded` if it goes into another one.
pub(crate) fn before_tables(
    page: String,
    most: usize,
    is_embedded: bool,
) -> Result<(String, bool), Refusal> {
    if !page.contains("<table") {
        return Ok((page, false));
    }
    let mut moves = Moves {
        is_embedded,
        ..Moves::default()
    };
    moves.read(&page)?;
    let Moves {
        mut all,
        mut tables,
        is_held,
        ..
    } = moves;
    if tables.is_empty() {
        return Ok((page, is_held));
    }
    // One in a cell can come before the one around it.
    tables.sort_unstable();
    let mut html = Html::new(page.len(), most);
    let mut parts: Vec<Part> = Vec::new();
    let mut next = Some(Part {
        at: 0,
        end: page.len(),
        done: 0,
        next: NONE,
    });
    loop {
        if let Some(part) = next.take() {
            parts.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            parts.push(part);
        }
        let Some(part) = parts.last_mut() else {
            break;
        };
        // A table that something comes before, or what is somewhere else, whichever is first.
        let table = tables.partition_point(|it| (it.0 as usize) < part.done);
        let mut table = tables.get_mut(table);
        table = table.filter(|it| (it.0 as usize) < part.end);
        let away = all.partition_point(|it| (it.start as usize) < part.done);
        let away = all.get(away).filter(|it| (it.start as usize) < part.end);
        let to = match (&table, away) {
            (Some(table), Some(away)) => table.0.min(away.start) as usize,
            (Some(table), None) => table.0 as usize,
            (None, Some(away)) => away.start as usize,
            (None, None) => part.end,
        };
        html.push(page.get(part.at..to).unwrap_or_default());
        (part.at, part.done) = (to, to + 1);
        let first = if to == part.end {
            let last = parts.pop();
            last.map_or(NONE, |it| it.next)
        } else if let Some(away) = away.filter(|it| it.start as usize == to) {
            part.at = away.end as usize;
            part.done = part.at.max(to + 1);
            NONE
        } else {
            table.map_or(NONE, |it| std::mem::replace(&mut it.1, NONE))
        };
        // Each is taken only once, so this ends, whatever is on the page.
        next = all.get_mut(first as usize).map(|it| Part {
            at: it.start as usize,
            end: it.end as usize,
            done: it.start as usize + 1,
            next: std::mem::replace(&mut it.next, NONE),
        });
    }
    Ok((html.finish()?, is_held))
}
