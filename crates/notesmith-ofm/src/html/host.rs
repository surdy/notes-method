//! How far away the computer is that an address of the web leads to.
//!
//! A copy goes to others, and a picture in it loads by itself. On the computer of whoever opens it, a request to that same computer, or to another one in
//! their network, could do something there. A link does that only if they click on it, so it may lead into their network, but not to the computer itself.
//! Browsers read many spellings of that as one, such as `127.1`, `0x7f.1`, `%31%32%37.0.0.1` and `localho\u{17f}t`. So nothing
//! here looks for those: **what is not known to be another computer counts as this one**.

use std::borrow::Cow;
use std::net::Ipv6Addr;
use unicode_normalization::UnicodeNormalization;

/// In the order of how far that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reach {
    /// The computer itself on which somebody opens the address, or perhaps that.
    Itself,
    /// Another one in the network that it is in.
    Near,
    /// Any other.
    Far,
}

/// Names that every network has for itself end like this. In order.
const NEAR: [&str; 6] = ["home", "home.arpa", "internal", "intranet", "lan", "local"];
/// The computer itself can have such names too. Many systems give it those with a number, and some programs for containers the last two.
const ITSELF: [&str; 7] = [
    "arpa",
    "localdomain",
    "localdomain4",
    "localdomain6",
    "localhost",
    "docker.internal",
    "containers.internal",
];

/// `rest` is what an address has behind its `http://` or `https://`.
///
/// Another name can still lead to this computer, if whoever has the name wants that. Nobody can see that in an address.
pub(super) fn reach_of(rest: &str) -> Reach {
    // A browser drops some of these, wherever they are.
    if rest.chars().any(char::is_control) {
        return Reach::Itself;
    }
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (server, path) = rest.split_at_checked(end).unwrap_or_default();
    // Not all programs take it for a `/`. For the others, what is behind it is still of the server.
    if path.starts_with('\\') {
        return Reach::Itself;
    }
    let host = match server.rsplit_once('@') {
        // Nor do all agree where the name of the user ends then.
        Some((user, _)) if user.contains('@') => return Reach::Itself,
        Some((_, host)) => host,
        None => server,
    };
    let Some(host) = decoded(host) else {
        return Reach::Itself;
    };
    if let Some(six) = host.strip_prefix('[') {
        let six = six.split_once(']').filter(|(_, port)| is_port(port));
        let address = six.and_then(|(it, _)| it.parse().ok());
        return address.map_or(Reach::Itself, |it| of_six(&it));
    }
    let (name, port) = host
        .split_at_checked(host.find(':').unwrap_or(host.len()))
        .unwrap_or_default();
    if is_port(port) {
        of_name(name)
    } else {
        Reach::Itself
    }
}

/// With what `%` and two digits stand for, as a browser reads a host. None if that is no text.
fn decoded(host: &str) -> Option<Cow<'_, str>> {
    if !host.contains('%') {
        return Some(Cow::Borrowed(host));
    }
    let bytes = super::picture::percent_decoded(host);
    String::from_utf8(bytes).ok().map(Cow::Owned)
}

fn is_port(text: &str) -> bool {
    let digits = text.strip_prefix(':').unwrap_or(text);
    (text.is_empty() || text.starts_with(':')) && digits.bytes().all(|it| it.is_ascii_digit())
}

fn of_name(name: &str) -> Reach {
    // As browsers make other letters into those of a name: `\u{17f}` is an `s`, and `\u{ff11}` a `1`.
    let name: String = name.nfkc().flat_map(char::to_lowercase).nfkc().collect();
    let name = name.replace('\u{3002}', ".");
    let name = name.strip_suffix('.').unwrap_or(&name);
    let is_known =
        |it: char| !it.is_ascii() || it.is_ascii_alphanumeric() || matches!(it, '-' | '_' | '.');
    if !name.chars().all(is_known) || name.split('.').any(str::is_empty) {
        return Reach::Itself;
    }
    let last = name.rsplit('.').next().unwrap_or_default();
    // Browsers drop some characters that nobody sees, and these are no letters, but for some. Without them it could be another name.
    let is_letter = |it: char| !it.is_ascii() && it.is_alphabetic() && !is_blank_letter(it);
    let hexadecimal = last.strip_prefix("0x");
    let is_number = last.bytes().all(|it| it.is_ascii_digit())
        || hexadecimal.is_some_and(|it| it.bytes().all(|it| it.is_ascii_hexdigit()));
    if is_number {
        return four(name).map_or(Reach::Itself, of_four);
    }
    let is_in = |all: &[&str]| {
        let mut all = all.iter();
        all.any(|it| {
            name.strip_suffix(it)
                .is_some_and(|start| start.is_empty() || start.ends_with('.'))
        })
    };
    // One word is a name in the network of whoever reads it.
    if name.contains('.') && !is_in(&NEAR) && !is_in(&ITSELF) {
        let is_known = last.is_ascii() || last.chars().all(is_letter);
        return if is_known { Reach::Far } else { Reach::Itself };
    }
    // Many computers have names such as `ip6-localhost` for themselves.
    let is_own = |it: &str| name.contains(it);
    let is_itself =
        is_in(&ITSELF) && !is_in(&NEAR[1..2]) || ["localhost", "loopback"].into_iter().any(is_own);
    let is_known = name.chars().all(|it| it.is_ascii() || is_letter(it));
    if is_itself || !is_known {
        Reach::Itself
    } else {
        Reach::Near
    }
}

/// Letters by their kind, but nothing is there to be seen.
fn is_blank_letter(it: char) -> bool {
    matches!(
        it,
        '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}'
    )
}

/// The address that a browser reads there: up to four numbers, of which the last stands for all that are missing.
fn four(name: &str) -> Option<u32> {
    let count = name.split('.').count();
    let mut all = 0;
    for (at, number) in name.split('.').enumerate() {
        let number = number_of(number)?;
        if at + 1 < count {
            all |= u32::try_from(number)
                .ok()
                .filter(|it| *it < 256 && at < 3)?
                << (24 - 8 * at);
        } else {
            let bits = 32_u32
                .checked_sub(8 * u32::try_from(at).ok()?)
                .filter(|it| *it > 0)?;
            all |= u32::try_from(number)
                .ok()
                .filter(|it| u64::from(*it) < 1 << bits)?;
        }
    }
    Some(all)
}

fn number_of(text: &str) -> Option<u64> {
    let is_digit = |it: u8| it.is_ascii_hexdigit();
    if text.is_empty() || !text.bytes().all(|it| is_digit(it) || it == b'x') {
        return None;
    }
    match (text.strip_prefix("0x"), text.strip_prefix('0')) {
        (Some(""), _) | (None, Some("")) => Some(0),
        (Some(digits), _) => u64::from_str_radix(digits, 16).ok(),
        (None, Some(digits)) => u64::from_str_radix(digits, 8).ok(),
        _ => text.parse().ok(),
    }
}

fn of_four(address: u32) -> Reach {
    let [a, b, _, _] = address.to_be_bytes();
    match (a, b) {
        // The last ones are for many computers at once.
        (0 | 127 | 224.., _) => Reach::Itself,
        (10, _) | (100, 64..=127) | (169, 254) | (172, 16..=31) | (192, 168) => Reach::Near,
        _ => Reach::Far,
    }
}

/// Also by one of the four numbers in it, in any of the ways that there are for that.
fn of_six(address: &Ipv6Addr) -> Reach {
    let [a, b, c, d, e, f, g, h] = address.segments();
    let itself = match a {
        // For many computers at once.
        0xff00.. => Reach::Itself,
        0xfc00..=0xfdff | 0xfe80..=0xfeff => Reach::Near,
        _ => Reach::Far,
    };
    let four = |high: u16, low: u16| of_four(u32::from(high) << 16 | u32::from(low));
    let inside = match (a, b, c, d) {
        // `::1` and `::` are such numbers too.
        (0, 0, 0, 0) => four(g, h),
        (0x64, 0xff9b, 0, 0) if (e, f) == (0, 0) => four(g, h),
        // Each network has the number at a place of its own there.
        (0x64, 0xff9b, _, _) => Reach::Itself,
        (0x2002, high, low, _) => four(high, low),
        // Teredo has it with all bits the other way round.
        (0x2001, 0, _, _) => four(!g, !h),
        _ if e & 0xfcff == 0 && f == 0x5efe => four(g, h),
        _ => Reach::Far,
    };
    itself.min(inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_in_all_spellings() {
        for own in [
            "",
            "/127.0.0.1/",
            "localhost",
            "LocalHost:27183/x",
            "localhost.",
            "localhost..",
            "a.localhost",
            "localho\u{17f}t",
            "a.\u{24db}\u{24de}\u{24d2}\u{24d0}\u{24db}\u{24d7}\u{24de}\u{24e2}\u{24e3}",
            "local%68ost",
            "local\u{ad}host",
            "a.localhost\u{3164}",
            "localhost.\u{3164}",
            "a.local\u{200b}host",
            "localhost\u{3002}",
            "localhost.localdomain",
            "localhost4",
            "localhost4.localdomain4",
            "LOCALHOST6.localdomain6.:80",
            "localdomain4",
            "a.localdomain",
            "ip6-localhost",
            "ip6-loopback:80",
            "localhost.lan",
            "host.docker.internal",
            "host.containers.internal",
            "1.0.0.127.in-addr.arpa",
            "comp\u{ad}uter",
            "\u{3164}computer",
            "a\u{200b}.local",
            "127.0.0.1",
            "127.1",
            "127.0.0.1.",
            "0x7f.1",
            "0X7F.0.0x0.1",
            "0177.0.0.1",
            "0x7f000001",
            "017700000001",
            "2130706433",
            "0",
            "0x",
            "0.0.0.0",
            "%31%32%37.0.0.1",
            "%31%32%37%2e0%2E0.1",
            "%2531.0.0.1",
            "\u{ff11}\u{ff12}\u{ff17}.0.0.1",
            "127\u{3002}0\u{ff0e}0\u{ff61}1",
            "\u{2460}27.0.0.1",
            "1.2.3.256",
            "1.2.3.4.5",
            "256.1",
            "1.2.3.08",
            "99999999999999999999",
            "u:p@127.0.0.1",
            "a.example@127.0.0.1",
            "a.example@b.example@127.0.0.1",
            "127.0.0.1@a.example@b.example",
            "a.example%40127.0.0.1",
            "a.example\\@127.0.0.1",
            "a.example\\",
            "\\127.0.0.1",
            "127.0\t.0.1",
            "\n127.0.0.1",
            "a.example/\t",
            " 127.0.0.1",
            "127.0.0.1 ",
            "127.0.0.1:80/",
            "a.example:8x",
            "224.0.0.1",
            "255.255.255.255",
            "[ff02::1]",
            "[::1]",
            "[::1]:80",
            "%5B::1%5D",
            "[::]",
            "[0:0:0:0:0:0:0:1]",
            "[::127.0.0.1]",
            "[::ffff:127.0.0.1]",
            "[::ffff:7f00:1]",
            "[::ffff:0:127.0.0.1]",
            "[64:ff9b::127.0.0.1]",
            "[2002:7f00:1::]",
            "[2001:0:1::80ff:fffe]",
            "[fe80::5efe:127.0.0.1]",
            "[fe80::200:5efe:7f00:1]",
            "[fd00::5efe:0.0.0.0]",
            "[2001:db8::5efe:127.0.0.1]",
            "[64:ff9b:1::1]",
            "[fe80::1%25eth0]",
            "[::1%25lo]",
            "[::1",
            "[::1]a.example",
            "a..example",
            ".example",
            "a b.example",
        ] {
            assert_eq!(reach_of(own), Reach::Itself, "{own}");
        }
    }

    #[test]
    fn others_in_the_same_network() {
        for near in [
            "computer",
            "computer.local",
            "10.0.0.1",
            "10.255.255.255",
            "0xa.1",
            "100.64.0.1",
            "100.127.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.0.1",
            "192.168.1.5",
            "3232235777",
            "[::ffff:192.168.1.5]",
            "[fc00::1]",
            "[fd12::1]",
            "[fe80::1]",
            "[fec0::1]",
            "COMPUTER:8080/x",
            "computer.",
            "my-nas_2",
            "m\u{fc}ller",
            "xn--mller-kva.local",
            "printer.lan",
            "a.b.internal",
            "a.intranet",
            "router.home",
            "a.home.arpa",
            "home.arpa",
            "%63omputer",
            "u:p@192.168.1.5",
            "192.168.257",
            "[::10.0.0.1]",
            "[64:ff9b::10.0.0.1]",
            "[2002:c0a8:105::]",
            "[fe80::5efe:9.0.0.1]",
        ] {
            assert_eq!(reach_of(near), Reach::Near, "{near}");
        }
    }

    #[test]
    fn other_computers() {
        for other in [
            "a.example",
            "A.Example./x",
            "a.example:8443/x?y=http://127.0.0.1#z",
            "u:p@a.example/@127.0.0.1",
            "a_b.xn--p1ai",
            "m\u{fc}ller.example",
            "m%C3%BCller.example",
            "\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.\u{440}\u{444}",
            "localhost.example",
            "127.0.0.1.example",
            "127.example",
            "1.example/a b",
            "9.255.255.255",
            "11.0.0.1",
            "100.63.0.1",
            "100.128.0.1",
            "169.253.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "192.167.0.1",
            "223.0.0.1",
            "93.184.216.34:80",
            "0x5db8d822",
            "93.12113954",
            "[2001:db8::1]",
            "[2001:db8::1]:80/x",
            "%5B2001:db8::1%5D/",
            "[::ffff:9.0.0.1]",
            "[fb00::1]",
        ] {
            assert_eq!(reach_of(other), Reach::Far, "{other}");
        }
    }
}
