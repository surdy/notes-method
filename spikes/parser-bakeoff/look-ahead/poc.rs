// From the independent review of issue 315: the prototype's look-ahead rules for emphasis and
// strong (../src/scratch/inlines.rs), answered in O(1) from tables that one pass over the
// paragraph builds. Run it with `../run.sh look-ahead`.
//
// It differs from the prototype in one point: white space is that of ASCII here, and that of
// Unicode there. Links, code, highlights and HTML are not covered.
use std::time::Instant;

fn ws(b: &[u8]) -> bool { b.iter().all(|c| matches!(c, b' ' | b'\n' | b'\t' | b'\r' | 0x0c | 0x0b)) }

// --- the prototype's rules, literally ---
fn strong_naive(b: &[u8]) -> Option<usize> {
    let m = b[0];
    if b.get(1) != Some(&m) { return None; }
    let mut end = 2;
    while end + 1 < b.len() {
        if b[end] == m && b[end + 1] == m && b.get(end + 2) != Some(&m) {
            if ws(&b[2..end]) { return None; }
            return Some(end - 2);
        }
        if b[end] == m && b[end + 1] == m && ws(&b[2..end]) && end > 2 { return None; }
        end += if b[end] == b'\\' { 2 } else { 1 };
    }
    None
}
fn emphasis_naive(b: &[u8]) -> Option<usize> {
    let m = b[0];
    let mut end = 1;
    while end < b.len() {
        if b[end] == b'\\' { end += 2; continue; }
        if b[end] != m { end += 1; continue; }
        let next = b.get(end + 1).copied();
        if next == Some(m) { end += 2; continue; }
        if ws(&b[1..end]) || b[end - 1] == m { return None; }
        let in_word = next.is_some_and(|n| n.is_ascii_alphanumeric() || n == b'_');
        if m == b'*' || !in_word { return Some(end - 1); }
        end += 1;
    }
    None
}

// --- the same answers from tables ---
const NONE: usize = usize::MAX;
#[derive(Clone, Copy, PartialEq)] enum Kind { Kill, Close, Skip }
struct PerMark { m: u8, run_end: Vec<usize>, vis_start: Vec<usize>, next_pair: Vec<usize>, next_single: Vec<usize>, next_term: Vec<usize>, kind: Vec<Kind> }
struct Tables<'a> { b: &'a [u8], next_non_ws: Vec<usize>, marks: [PerMark; 2] }

impl<'a> Tables<'a> {
    fn new(b: &'a [u8]) -> Self {
        let n = b.len();
        // A byte is escaped if an odd run of backslashes is in front of it.
        let mut escaped = vec![false; n + 1];
        let mut i = 0;
        while i < n { if b[i] == b'\\' { if i + 1 < n { escaped[i + 1] = true; } i += 2; } else { i += 1; } }
        let mut next_non_ws = vec![n; n + 1];
        for i in (0..n).rev() { next_non_ws[i] = if ws(&b[i..i + 1]) { next_non_ws[i + 1] } else { i }; }
        let per = |m: u8| {
            let mut run_end = vec![0; n + 1];
            let mut vis_start = vec![0; n + 1];
            let mut next_pair = vec![NONE; n + 2];
            let mut next_single = vec![NONE; n + 2];
            let mut next_term = vec![NONE; n + 2];
            let mut kind = vec![Kind::Skip; n + 1];
            let mut i = n;
            while i > 0 {
                i -= 1;
                next_pair[i] = next_pair[i + 1]; next_single[i] = next_single[i + 1]; next_term[i] = next_term[i + 1];
                if b[i] != m { continue; }
                // A run of the marker, s..e. Its first byte may be escaped; the scan then enters at vs.
                let e = i + 1;
                let mut s = i;
                while s > 0 && b[s - 1] == m { s -= 1; }
                let vs = if escaped[s] { s + 1 } else { s };
                for j in s..e { run_end[j] = e; vis_start[j] = vs; }
                let (after_pair, after_single, after_term) = (next_pair[e], next_single[e], next_term[e]);
                // Pairs are taken from the front, so a run of odd length leaves one marker at its end.
                let single = if vs < e && (e - vs) % 2 == 1 { e - 1 } else { NONE };
                if single != NONE {
                    kind[single] = if b[single - 1.min(single)] == m && single > 0 { Kind::Kill }
                        else if m == b'*' || !b.get(e).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') { Kind::Close }
                        else { Kind::Skip };
                }
                for j in (s..e).rev() {
                    next_pair[j] = if j >= vs && j + 1 < e { j } else if j < vs && vs + 1 < e { vs } else { after_pair };
                    next_single[j] = if single != NONE { single } else { after_single };
                    next_term[j] = if single != NONE && kind[single] != Kind::Skip { single } else { after_term };
                }
                i = s;
            }
            PerMark { m, run_end, vis_start, next_pair, next_single, next_term, kind }
        };
        Tables { b, next_non_ws, marks: [per(b'*'), per(b'_')] }
    }
    fn only_ws(&self, from: usize, to: usize) -> bool { self.next_non_ws[from.min(self.b.len())] >= to }
    fn of(&self, m: u8) -> &PerMark { if m == b'*' { &self.marks[0] } else { &self.marks[1] } }

    /// As `strong_naive(&b[at..limit])`.
    fn strong(&self, at: usize, limit: usize) -> Option<usize> {
        let (b, t) = (self.b, self.of(self.b[at]));
        if at + 1 >= limit || b[at + 1] != t.m { return None; }
        let p = at + 2;
        let q = t.next_pair[p.min(b.len())];
        if q == NONE || q + 1 >= limit { return None; }
        let end = t.run_end[q].min(limit) - 2;
        if end > q && q > p && self.only_ws(p, q) { return None; }
        if self.only_ws(p, end) { return None; }
        Some(end - p)
    }
    /// As `emphasis_naive(&b[at..limit])`.
    fn emphasis(&self, at: usize, limit: usize) -> Option<usize> {
        let (b, t) = (self.b, self.of(self.b[at]));
        let p = at + 1;
        let mut from = p;
        if p < limit && b[p] == t.m {
            let end = t.run_end[p].min(limit);
            if (end - p) % 2 == 1 { return None; }
            from = end;
        }
        if from >= limit { return None; }
        // The run that touches the limit is cut there, so its own entries do not hold.
        let last = limit - 1;
        let (valid_before, extra) = if b[last] == t.m {
            let vs = t.vis_start[last];
            let extra = (vs <= last && vs >= from && (limit - vs) % 2 == 1)
                .then(|| (last, if b[last - 1] == t.m { Kind::Kill } else { Kind::Close }));
            (vs.max(from).min(if vs > last { limit } else { usize::MAX }), extra)
        } else { (limit, None) };
        let pick = |table: &Vec<usize>| {
            let j = table[from];
            if j != NONE && j < valid_before { Some((j, t.kind[j])) } else { extra }
        };
        let (first, _) = pick(&t.next_single)?;
        if self.only_ws(p, first) { return None; }
        match pick(&t.next_term)? { (j, Kind::Close) => Some(j - p), _ => None }
    }
}

// --- a small inline parser over either, to compare whole results and time ---
fn parse(b: &[u8], range: std::ops::Range<usize>, tables: Option<&Tables>, depth: usize, out: &mut Vec<(usize, usize, u8)>) {
    let mut at = range.start;
    while at < range.end {
        match b[at] {
            b'\\' => at += 2,
            b'*' | b'_' => {
                let strong = match tables { Some(t) => t.strong(at, range.end), None => strong_naive(&b[at..range.end]) };
                let found = strong.map(|inside| (2, inside)).or_else(|| {
                    let emphasis = match tables { Some(t) => t.emphasis(at, range.end), None => emphasis_naive(&b[at..range.end]) };
                    emphasis.map(|inside| (1, inside))
                });
                match found {
                    Some((mark, inside)) => {
                        out.push((at, inside, mark as u8));
                        // A limit on nesting, which a real parser needs. What Obsidian does there is not known.
                        if depth < 64 { parse(b, at + mark..at + mark + inside, tables, depth + 1, out); }
                        at += inside + 2 * mark;
                    }
                    None => at += 1,
                }
            }
            _ => at += 1,
        }
    }
}

fn main() {
    // 1. Every opener and every limit of many short random texts.
    let alphabet = b"**__\\a 1\n*_";
    let mut state = 0x2545F4914F6CDD1Du64;
    let mut next = move || { state ^= state << 13; state ^= state >> 7; state ^= state << 17; state };
    let (mut queries, mut wrong) = (0u64, 0u64);
    for _ in 0..400_000 {
        let n = 1 + (next() % 16) as usize;
        let text: Vec<u8> = (0..n).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect();
        let tables = Tables::new(&text);
        for at in 0..n {
            if !matches!(text[at], b'*' | b'_') { continue; }
            for limit in at + 1..=n {
                queries += 2;
                let (a, b) = (strong_naive(&text[at..limit]), tables.strong(at, limit));
                let (c, d) = (emphasis_naive(&text[at..limit]), tables.emphasis(at, limit));
                if (a != b || c != d) && wrong < 5 {
                    println!("DIFF {:?} at {at} limit {limit}: strong {a:?} {b:?}, emphasis {c:?} {d:?}", String::from_utf8_lossy(&text));
                }
                wrong += u64::from(a != b) + u64::from(c != d);
            }
        }
    }
    println!("look-ahead queries {queries}, different from the literal rule: {wrong}");
    // Every text up to nine bytes long of the bytes that the rules tell apart.
    let (mut queries, mut wrong) = (0u64, 0u64);
    for length in 1..=9u32 {
        for number in 0..5usize.pow(length) {
            let digits = (0..length).scan(number, |rest, _| { let digit = *rest % 5; *rest /= 5; Some(digit) });
            let text: Vec<u8> = digits.map(|digit| b"*_\\a "[digit]).collect();
            let tables = Tables::new(&text);
            for at in (0..text.len()).filter(|&at| matches!(text[at], b'*' | b'_')) {
                for limit in at + 1..=text.len() {
                    queries += 2;
                    wrong += u64::from(strong_naive(&text[at..limit]) != tables.strong(at, limit));
                    wrong += u64::from(emphasis_naive(&text[at..limit]) != tables.emphasis(at, limit));
                }
            }
        }
    }
    println!("every text up to 9 bytes: queries {queries}, different: {wrong}");
    // 2. Whole texts.
    let mut different = 0;
    for _ in 0..20_000 {
        let n = 1 + (next() % 300) as usize;
        let text: Vec<u8> = (0..n).map(|_| alphabet[(next() % alphabet.len() as u64) as usize]).collect();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        parse(&text, 0..n, None, 0, &mut a);
        parse(&text, 0..n, Some(&Tables::new(&text)), 0, &mut b);
        different += usize::from(a != b);
    }
    println!("whole texts different: {different} of 20000");
    // 3. Time.
    for (name, piece, tail) in [("open emphasis", "*a ", ""), ("open both", "*a _b ", ""), ("underscores in words", "_a_b ", ""), ("nested, closed", "*a **b ", "c** d* "), ("closed", "*a* ", ""), ("stars", "*", "")] {
        print!("{name:<22}");
        for power in [14, 16, 18, 20] {
            let count = (1usize << power) / piece.len();
            let text = if tail.is_empty() { piece.repeat(count) } else { piece.repeat(count / 2) + &tail.repeat(count / 2) };
            let b = text.as_bytes();
            let time = |tables: bool| {
                let start = Instant::now();
                let mut out = Vec::new();
                let t = tables.then(|| Tables::new(b));
                parse(b, 0..b.len(), t.as_ref(), 0, &mut out);
                (start.elapsed().as_secs_f64() * 1e3, out.len())
            };
            let (fast, nodes) = time(true);
            let slow = if power <= 16 { format!("{:.1}", time(false).0) } else { "-".into() };
            print!("  {}KiB: tables {fast:.2} ms, literal {slow} ms, {nodes} nodes;", 1 << (power - 10));
        }
        println!();
    }
}
