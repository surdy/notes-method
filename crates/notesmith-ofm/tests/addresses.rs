//! Addresses without markers: `https://…`, `www.…` and `a@b.cd`. Names in comments are cases of the parity corpus.

use notesmith_ofm::html::{Options, write};
use notesmith_ofm::{DEEPEST_INLINE, Kind, NoFiles, parse};

/// The inside of the paragraph on the page. An address is `⟨shown⟩`, or `⟨shown → href⟩` if it has an `aria-label`,
/// which has to say the same as the `href`.
fn inside(source: &str) -> String {
    let options = Options {
        strict_line_breaks: true,
        ..Options::default()
    };
    let page = write(&parse(source).unwrap(), "a.md", &options, &NoFiles).unwrap();
    let inside = page.strip_prefix("<p dir=\"auto\">");
    let inside = inside.and_then(|it| it.strip_suffix("</p>")).unwrap();
    let mut parts = inside.split("<a href=\"");
    let mut result = parts.next().unwrap().to_string();
    for part in parts {
        let (href, rest) = part.split_once('"').unwrap();
        let (attributes, rest) = rest.split_once('>').unwrap();
        let (shown, after) = rest.split_once("</a>").unwrap();
        let class = " class=\"external-link\" rel=\"noopener nofollow\"";
        let label = format!(" aria-label=\"{href}\" data-tooltip-position=\"top\"");
        let attributes = attributes.strip_prefix(class).unwrap();
        let attributes = attributes.strip_suffix(" target=\"_blank\"").unwrap();
        if attributes.is_empty() {
            assert_eq!(href, shown, "{source:?}");
            result += &format!("⟨{shown}⟩{after}");
        } else {
            assert_eq!(attributes, label, "{source:?}");
            result += &format!("⟨{shown} → {href}⟩{after}");
        }
    }
    result
}

fn check(source: &str, expected: &str) {
    assert_eq!(inside(source), expected, "{source:?}");
}

#[test]
fn as_captured() {
    // autolinks/minimal-bare-email
    check(
        "someone@example.com",
        "⟨someone@example.com → mailto:someone@example.com⟩",
    );
    // autolinks/minimal-bare-url
    check("https://example.com", "⟨https://example.com⟩");
    // autolinks/boundary-after-punctuation
    check(
        "\"https://example.com\" *https://example.com* _https://example.com_",
        "\"⟨https://example.com\" → https://example.com%22⟩ <em>⟨https://example.com⟩</em> <em>⟨https://example.com⟩</em>",
    );
    // autolinks/boundary-escaped-star-in-path
    check(
        "www.example.com/\\* foo*",
        "⟨www.example.com/\\ → http://www.example.com/%5C⟩<em> foo</em>",
    );
    // autolinks/boundary-inside-word
    check("ahttps://example.com", "a⟨https://example.com⟩");
    // autolinks/boundary-markup-inside
    check(
        "https://example.com/a_b_c*d*e==f==~~g~~",
        "⟨https://example.com/a_b_c*d*e==f==~~g⟩~~",
    );
    // autolinks/boundary-no-dot
    check(
        "http://localhost http://localhost:8080/x",
        "http://localhost http://localhost:8080/x",
    );
    // autolinks/boundary-other-schemes
    check(
        "obsidian://open?vault=x ftp://example.com mailto:a@example.com file:///tmp/x",
        "obsidian://open?vault=x ftp://example.com mailto:⟨a@example.com → mailto:a@example.com⟩ file:///tmp/x",
    );
    // autolinks/boundary-uppercase
    check("HTTPS://EXAMPLE.COM", "⟨HTTPS://EXAMPLE.COM⟩");
    // autolinks/boundary-uppercase-scheme
    check("HTTP://example.com", "⟨HTTP://example.com⟩");
    // autolinks/boundary-uppercase-scheme-after-emphasis
    check("*x*HTTP://example.com", "<em>x</em>⟨HTTP://example.com⟩");
    // autolinks/boundary-uppercase-scheme-after-word
    check("see HTTP://example.com", "see HTTP://example.com");
    // autolinks/malformed-less-than-inside
    check("https://example.com/a<b", "⟨https://example.com/a⟩&lt;b");
    // autolinks/malformed-no-host
    check("https:// and http://", "https:// and http://");
    // autolinks/malformed-one-slash
    check("https:/example.com", "https:/example.com");
    // autolinks/malformed-space-in-angle
    check(
        "<https://example.com/a b>",
        "&lt;⟨https://example.com/a⟩ b&gt;",
    );
    // autolinks/malformed-unclosed-angle
    check("<https://example.com", "&lt;⟨https://example.com⟩");
    // autolinks/unicode-after-cjk
    check("文https://example.com 文字", "文⟨https://example.com⟩ 文字");
    // autolinks/unicode-before-cjk
    check(
        "https://example.com。文 https://example.com文",
        "⟨https://example.com。文 → https://example.com%E3%80%82%E6%96%87⟩ ⟨https://example.com文 → https://example.com%E6%96%87⟩",
    );
    // autolinks/unicode-email
    check(
        "jürgen@example.com",
        "jü⟨rgen@example.com → mailto:rgen@example.com⟩",
    );
    // autolinks/unicode-email-after-accent
    check(
        "xéa@example.com",
        "xé⟨a@example.com → mailto:a@example.com⟩",
    );
    // autolinks/unicode-host
    check(
        "https://münchen.example/straße",
        "https://münchen.example/straße",
    );
    // autolinks/unicode-path
    check(
        "https://example.com/日本語?q=🎉",
        "⟨https://example.com/日本語?q=🎉 → https://example.com/%E6%97%A5%E6%9C%AC%E8%AA%9E?q=%F0%9F%8E%89⟩",
    );
}

#[test]
fn as_captured_for_these_rules() {
    // autolinks/boundary-bare-then-stop-or-comma
    check(
        "https://example.com/a. https://example.com/a, https://example.com/a; https://example.com/a: b",
        "⟨https://example.com/a⟩. ⟨https://example.com/a⟩, ⟨https://example.com/a⟩; ⟨https://example.com/a⟩: b",
    );
    // autolinks/boundary-bare-then-exclamation-or-question
    check(
        "https://example.com/a! https://example.com/a? https://example.com/a… b",
        "⟨https://example.com/a⟩! ⟨https://example.com/a⟩? ⟨https://example.com/a… → https://example.com/a%E2%80%A6⟩ b",
    );
    // autolinks/boundary-bare-then-quotes
    check(
        "\"https://example.com/a\" 'https://example.com/a' https://example.com/a's b",
        "\"⟨https://example.com/a\" → https://example.com/a%22⟩ '⟨https://example.com/a'⟩ ⟨https://example.com/a's⟩ b",
    );
    // autolinks/boundary-bare-then-several-marks
    check(
        "https://example.com/a... https://example.com/a?! https://example.com/a., b",
        "⟨https://example.com/a⟩... ⟨https://example.com/a⟩?! ⟨https://example.com/a⟩., b",
    );
    // autolinks/boundary-bare-then-stop-and-line-ending
    check(
        "see https://example.com/a.\nb",
        "see ⟨https://example.com/a⟩.\nb",
    );
    // autolinks/boundary-bare-inside-parentheses
    check(
        "(https://example.com/a) (see https://example.com/a.) b",
        "(⟨https://example.com/a⟩) (see ⟨https://example.com/a.⟩) b",
    );
    // autolinks/boundary-bare-parentheses-in-path
    check(
        "https://example.com/a(b)c https://example.com/a(b) d",
        "⟨https://example.com/a(b)c⟩ ⟨https://example.com/a(b)⟩ d",
    );
    // autolinks/malformed-bare-parentheses-in-path
    check(
        "https://example.com/a(b)) https://example.com/a) https://example.com/(a b",
        "⟨https://example.com/a(b)⟩) ⟨https://example.com/a⟩) ⟨https://example.com/(a⟩ b",
    );
    // autolinks/boundary-bare-other-brackets-in-path
    check(
        "https://example.com/a[b]c https://example.com/a{d} [https://example.com/a] b",
        "⟨https://example.com/a[b]c → https://example.com/a%5Bb%5Dc⟩ ⟨https://example.com/a{d} → https://example.com/a%7Bd%7D⟩ [https://example.com/a] b",
    );
    // autolinks/boundary-bare-www-and-mail-in-parentheses
    check(
        "(www.example.com) (a@example.com) (www.example.com/b(c)) d",
        "(⟨www.example.com → http://www.example.com⟩) (⟨a@example.com → mailto:a@example.com⟩) (⟨www.example.com/b(c) → http://www.example.com/b(c)⟩) d",
    );
    // autolinks/boundary-bare-reference-at-the-end
    check(
        "https://example.com/?a&copy; b",
        "⟨https://example.com/?a⟩© b",
    );
    // autolinks/malformed-bare-reference-without-semicolon
    check(
        "https://example.com/?a&copy b https://example.com/?a&copy=c",
        "⟨https://example.com/?a© → https://example.com/?a&amp;copy⟩ b ⟨https://example.com/?a©=c → https://example.com/?a&amp;copy=c⟩",
    );
    // autolinks/boundary-bare-reference-in-the-middle
    check(
        "https://example.com/?a=1&amp;b=2 https://example.com/a&lt;b c",
        "⟨https://example.com/?a=1&amp;b=2 → https://example.com/?a=1&amp;b=2⟩ ⟨https://example.com/a&lt;b → https://example.com/a%3Cb⟩ c",
    );
    // autolinks/malformed-reference-before-at-sign
    check("&copy@ b", "&amp;copy@ b");
    // autolinks/malformed-reference-in-mail
    check(
        "a&copy@b.example",
        "a&amp;⟨copy@b.example → mailto:copy@b.example⟩",
    );
    // autolinks/boundary-bare-https-after-digit-or-mark
    check(
        "1https://example.com/a -https://example.com/a /https://example.com/a .https://example.com/a :https://example.com/a b",
        "1⟨https://example.com/a⟩ -⟨https://example.com/a⟩ /⟨https://example.com/a⟩ .⟨https://example.com/a⟩ :⟨https://example.com/a⟩ b",
    );
    // autolinks/boundary-bare-https-after-underscore
    check("a_https://example.com/a b", "a_⟨https://example.com/a⟩ b");
    // autolinks/boundary-bare-www-after-digit-or-mark
    check(
        "1www.example.com -www.example.com /www.example.com .www.example.com :www.example.com b",
        "1⟨www.example.com → http://www.example.com⟩ -⟨www.example.com → http://www.example.com⟩ /⟨www.example.com → http://www.example.com⟩ .⟨www.example.com → http://www.example.com⟩ :⟨www.example.com → http://www.example.com⟩ b",
    );
    // autolinks/boundary-bare-www-after-letter-or-underscore
    check(
        "awww.example.com a_www.example.com b",
        "a⟨www.example.com → http://www.example.com⟩ a_⟨www.example.com → http://www.example.com⟩ b",
    );
    // autolinks/boundary-bare-mail-after-mark
    check(
        "/a@example.com \"b@example.com\" :c@example.com ,d@example.com e",
        "/⟨a@example.com → mailto:a@example.com⟩ \"⟨b@example.com → mailto:b@example.com⟩\" :⟨c@example.com → mailto:c@example.com⟩ ,⟨d@example.com → mailto:d@example.com⟩ e",
    );
    // autolinks/unicode-bare-after-emoji
    check(
        "🎉https://example.com/a 🎉www.example.com 🎉a@example.com b",
        "🎉⟨https://example.com/a⟩ 🎉⟨www.example.com → http://www.example.com⟩ 🎉⟨a@example.com → mailto:a@example.com⟩ b",
    );
    // autolinks/malformed-bare-www-without-host
    check("www. www.. www www./a b", "www. www.. www www./a b");
    // autolinks/boundary-bare-www-one-name
    check("www.example www.example/a b", "www.example www.example/a b");
    // autolinks/boundary-bare-www-uppercase
    check(
        "WWW.example.com Www.EXAMPLE.com b",
        "WWW.example.com Www.EXAMPLE.com b",
    );
    // autolinks/boundary-bare-www-port-query-fragment
    check(
        "www.example.com:8080/a www.example.com?b www.example.com#c d",
        "⟨www.example.com:8080/a → http://www.example.com:8080/a⟩ ⟨www.example.com?b → http://www.example.com?b⟩ ⟨www.example.com#c → http://www.example.com#c⟩ d",
    );
    // autolinks/unicode-bare-www-beside-cjk
    check(
        "文www.example.com 文 www.example.com。文",
        "文⟨www.example.com → http://www.example.com⟩ 文 ⟨www.example.com。文 → http://www.example.com%E3%80%82%E6%96%87⟩",
    );
    // autolinks/boundary-bare-www-behind-scheme
    check(
        "http://www.example.com https://www.example.com. b",
        "⟨http://www.example.com⟩ ⟨https://www.example.com.⟩ b",
    );
    // autolinks/boundary-bare-underscore-in-host
    check(
        "https://a_b.example.com https://a.b_c.example www.a_b.example.com www.a.b_c.example d",
        "⟨https://a_b.example.com⟩ https://a.b_c.example ⟨www.a_b.example.com → http://www.a_b.example.com⟩ www.a.b_c.example d",
    );
    // autolinks/boundary-bare-ip-addresses
    check(
        "http://192.0.2.1 http://192.0.2.1:80/a http://[2001:db8::1]/b c",
        "⟨http://192.0.2.1⟩ ⟨http://192.0.2.1:80/a⟩ http://[2001:db8::1]/b c",
    );
    // autolinks/boundary-bare-user-in-host
    check(
        "https://a:b@example.com/c https://a@example.com b",
        "https://a:⟨b@example.com → mailto:b@example.com⟩/c https://⟨a@example.com → mailto:a@example.com⟩ b",
    );
    // autolinks/malformed-bare-dots-in-host
    check(
        "https://example.com./a https://a..example https://.example.com b",
        "⟨https://example.com./a⟩ https://a..example https://.example.com b",
    );
    // autolinks/malformed-bare-port
    check(
        "https://example.com:a https://example.com:/b https://example.com: c",
        "⟨https://example.com:a⟩ ⟨https://example.com:/b⟩ ⟨https://example.com⟩: c",
    );
    // autolinks/boundary-bare-mail-plus-and-dots
    check(
        "a+b@example.com a.b@example.com .c@example.com d.@example.com e",
        "⟨a+b@example.com → mailto:a+b@example.com⟩ ⟨a.b@example.com → mailto:a.b@example.com⟩ ⟨.c@example.com → mailto:.c@example.com⟩ ⟨d.@example.com → mailto:d.@example.com⟩ e",
    );
    // autolinks/malformed-bare-mail-two-at-signs
    check(
        "a@b@example.com c@@example.com d",
        "a@⟨b@example.com → mailto:b@example.com⟩ c@@example.com d",
    );
    // autolinks/malformed-bare-mail-without-dot
    check("a@example b", "a@example b");
    // autolinks/boundary-bare-mail-last-character
    check(
        "a@192.0.2.1 b@example.com- c@example.com_ d",
        "⟨a@192.0.2.1 → mailto:a@192.0.2.1⟩ ⟨b@example.com- → mailto:b@example.com-⟩ ⟨c@example.com_ → mailto:c@example.com_⟩ d",
    );
    // autolinks/boundary-bare-mail-then-mark
    check(
        "a@example.com. b@example.com, c@example.com! d@example.com/e f@example.com:1 g",
        "⟨a@example.com. → mailto:a@example.com.⟩ ⟨b@example.com → mailto:b@example.com⟩, ⟨c@example.com → mailto:c@example.com⟩! ⟨d@example.com → mailto:d@example.com⟩/e ⟨f@example.com → mailto:f@example.com⟩:1 g",
    );
    // autolinks/boundary-bare-mailto-in-sentence
    check(
        "see mailto:a@example.com?subject=b. or MAILTO:c@example.com d",
        "see mailto:⟨a@example.com → mailto:a@example.com⟩?subject=b. or MAILTO:⟨c@example.com → mailto:c@example.com⟩ d",
    );
    // autolinks/boundary-bare-code-inside
    check(
        "https://example.com/a`b`c d",
        "⟨https://example.com/a`b`c → https://example.com/a%60b%60c⟩ d",
    );
    // autolinks/boundary-bare-wikilink-inside
    check(
        "https://example.com/a[[b]]c d",
        "⟨https://example.com/a[[b]]c → https://example.com/a%5B%5Bb%5D%5Dc⟩ d",
    );
    // autolinks/boundary-bare-comment-inside
    check(
        "https://example.com/a%%b%%c d",
        "⟨https://example.com/a%%b%%c → https://example.com/a%25%25b%25%25c⟩ d",
    );
    // autolinks/boundary-bare-math-inside
    check(
        "https://example.com/a$b$c d",
        "⟨https://example.com/a$b$c⟩ d",
    );
    // autolinks/boundary-bare-pipe-and-backslash
    check(
        "https://example.com/a|b https://example.com/a\\b c",
        "⟨https://example.com/a|b → https://example.com/a%7Cb⟩ ⟨https://example.com/a\\b → https://example.com/a%5Cb⟩ c",
    );
    // autolinks/malformed-bare-after-open-bracket
    check(
        "[ https://example.com/a [www.example.com b",
        "[ ⟨https://example.com/a⟩ [⟨www.example.com → http://www.example.com⟩ b",
    );
    // autolinks/boundary-bare-cut-by-line-ending
    check(
        "https://example.com/a-\nb/c",
        "⟨https://example.com/a-⟩\nb/c",
    );
    // autolinks/boundary-bare-two-with-comma
    check(
        "https://example.com/a,https://example.com/b www.example.com,www.example.com/c d",
        "⟨https://example.com/a,https://example.com/b⟩ ⟨www.example.com,www.example.com/c → http://www.example.com,www.example.com/c⟩ d",
    );
}

/// Where Obsidian agrees with all captures, but none shows this.
#[test]
fn as_in_remark_parse() {
    // What is after the address decides, if it is only the end of all.
    check("a@b.cd.", "⟨a@b.cd → mailto:a@b.cd⟩.");
    check("a@b.cd.\nb", "⟨a@b.cd. → mailto:a@b.cd.⟩\nb");
    check("a@b.cd..", "⟨a@b.cd. → mailto:a@b.cd.⟩.");
    check("a@b.cd-", "a@b.cd-");
    check("a@b.cd_", "a@b.cd_");
    check("a@b.cd-\nc", "⟨a@b.cd- → mailto:a@b.cd-⟩\nc");
    check("a@b. c", "a@b. c");
    check("a@b.. c", "⟨a@b.. → mailto:a@b..⟩ c");
    check("https://a.b.", "⟨https://a.b⟩.");
    check("https://a.b.\nc", "⟨https://a.b.⟩\nc");
    check("https://a_b.c.", "https://a_b.c.");
    check("https://a_b.c. d", "⟨https://a_b.c.⟩ d");
    check("https://a.b..c", "⟨https://a.b..c⟩");
    check("https://a.b.. c", "⟨https://a.b⟩.. c");
    // Which of the two it is.
    check("www.a.b@c.de", "⟨www.a.b@c.de → http://www.a.b@c.de⟩");
    check("www.a@c.de", "⟨www.a@c.de → mailto:www.a@c.de⟩");
    check("www.a_b.c@d.ef", "⟨www.a_b.c@d.ef → mailto:www.a_b.c@d.ef⟩");
    check("awww.a.b@c.de", "⟨awww.a.b@c.de → mailto:awww.a.b@c.de⟩");
    check("https://https://a.b", "https://⟨https://a.b⟩");
    check("www.a_b.c. d", "⟨www.a_b.c. → http://www.a_b.c.⟩ d");
    check("www..www.a.b", "www..⟨www.a.b → http://www.a.b⟩");
    check(
        "a@b@c.de @f@g.hi",
        "a@⟨b@c.de → mailto:b@c.de⟩ @⟨f@g.hi → mailto:f@g.hi⟩",
    );
    check("a&b@c@d.ef", "a&amp;b@⟨c@d.ef → mailto:c@d.ef⟩");
    check("a b@: (c@d.ef", "a b@: (⟨c@d.ef → mailto:c@d.ef⟩");
    // The end of the path.
    check("https://a.b/c)d) e", "⟨https://a.b/c⟩)d) e");
    check("https://a.b/(c)d)) e", "⟨https://a.b/(c)d⟩)) e");
    check(
        "www.a.b/c)www.d.e/f) g",
        "⟨www.a.b/c → http://www.a.b/c⟩)⟨www.d.e/f → http://www.d.e/f⟩) g",
    );
    check(
        "www.a.b/c)d)www.e.f/(g)). h",
        "⟨www.a.b/c)d → http://www.a.b/c)d⟩)⟨www.e.f/(g) → http://www.e.f/(g)⟩). h",
    );
    check(
        "www.a.b/()c)www.d.e). h",
        "⟨www.a.b/()c → http://www.a.b/()c⟩)⟨www.d.e → http://www.d.e⟩). h",
    );
    check("https://a.b/c;; d", "⟨https://a.b/c;⟩; d");
    check(
        "https://a.b/c&#38; d",
        "⟨https://a.b/c&amp; → https://a.b/c&amp;#38⟩; d",
    );
    check("https://a.b/c&x; d", "⟨https://a.b/c⟩&amp;x; d");
    check("https://a.b/&;", "⟨https://a.b/&amp;⟩;");
    check("https://a.b\u{a0}c", "⟨https://a.b⟩&nbsp;c");
    // An address comes before all else, but another scheme only at the start and after a node.
    check("_a_b@c.de f", "⟨_a_b@c.de → mailto:_a_b@c.de⟩ f");
    check("_a@b.cd_", "<em>⟨a@b.cd → mailto:a@b.cd⟩</em>");
    check("_a@b.cd_ e", "⟨_a@b.cd_ → mailto:_a@b.cd_⟩ e");
    check("*HTTP://a.b*", "<em>⟨HTTP://a.b⟩</em>");
    check("&amp;HTTP://a.b", "&amp;HTTP://a.b");
    check("\\*HTTPS://a.b", "*⟨HTTPS://a.b⟩");
    check("a  \nHTTP://a.b", "a<br>\n⟨HTTP://a.b⟩");
    check("a\nHTTP://a.b", "a\nHTTP://a.b");
    check("a * HTTP://a.b", "a * HTTP://a.b");
    // The end of emphasis makes another host, which has no `_`.
    check("www.x_www.c.d_", "www.x<em>⟨www.c.d → http://www.c.d⟩</em>");
    // Entities do not go over the place where a text is cut, but they do in an address.
    check("&copya@b.cd", "&amp;⟨copya@b.cd → mailto:copya@b.cd⟩");
    check("&copy;a@b.cd", "©⟨a@b.cd → mailto:a@b.cd⟩");
    check("&copy.a@ &copy=a@ &copy @", "&amp;copy.a@ ©=a@ © @");
    check("&#169@ &#169;@", "&amp;#169@ ©@");
    check("_&copy_@", "<em>©</em>@");
    check(
        "https://a.b/?&copy@",
        "⟨https://a.b/?©@ → https://a.b/?&amp;copy@⟩",
    );
}

/// Captured, but not in the corpus yet.
#[test]
fn ends_of_addresses() {
    check("https://example.com/a_ b", "⟨https://example.com/a⟩_ b");
    check("https://example.com/a__", "⟨https://example.com/a⟩__");
    let href = "http://www.example.com/a_b";
    let expected = format!("⟨www.example.com/a_b → {href}⟩_ c");
    check("www.example.com/a_b_ c", &expected);
    let expected = "see ⟨www.example.com. → http://www.example.com.⟩ Next";
    check("see www.example.com. Next", expected);
    // Highlights are not read yet, but the address behind one is whole.
    let expected = "==a== ⟨https://example.com/b==c⟩";
    check("==a== https://example.com/b==c", expected);
    let shown = "https://example.com/?m=me@example.org";
    let expected = format!(" ⟨{shown}%%b → {shown}%25%25b⟩");
    check(&format!("%%a%% {shown}%%b"), &expected);
    // A `|` ends the address in a cell, and a mail in it is no link of its own.
    let source = format!("|a|b|\n|-|-|\n| {shown}|x |");
    let note = parse(&source).unwrap();
    let addresses = note.walk().filter(|id| note.kind(*id) == Kind::Address);
    let shown_in: Vec<_> = addresses.map(|id| note.source(id)).collect();
    assert_eq!(shown_in, [shown]);
}

/// The text of a link has none, nor what is between `<a …>` and `</a>`, or an image.
#[test]
fn where_there_are_none() {
    let count = |source: &str| {
        let note = parse(source).unwrap();
        let count = note
            .descendants(note.root())
            .filter(|id| note.kind(*id) == Kind::Address);
        count.count()
    };
    for (source, expected) in [
        // autolinks/boundary-bare-www-and-mail-in-link-text
        ("[www.example.com](b) [a@example.com](c)", 0),
        // autolinks/boundary-bare-between-link-tags and autolinks/boundary-bare-in-picture-text
        (
            "<a href=\"b\">https://example.com/c</a> https://example.com/d",
            1,
        ),
        ("![https://example.com/a](https://example.com/b.png)", 0),
        // From remark-parse 8 alone.
        ("<a b>www.a.bc\n\nd@e.fg", 0),
        ("[a](b)www.a.bc", 1),
        ("`www.a.bc` [[www.a.bc]] ![[www.a.bc]]", 0),
        ("[&copy@](b) www.a.bc", 1),
        // In a comment, and right after it.
        ("%%www.a.bc%%", 1),
        ("%% www.a.bc %% www.a.bc/%%", 2),
        // They belong to what is around them, until #321 reads it.
        ("==www.a.bc==", 0),
        ("== www.a.bc == www.a.bc/==", 2),
        // Nothing in an address that is none: not a mail, nor what is in marks.
        ("==https://example.com/u/me@example.org==", 0),
        ("==https://a.b/*c@d.ef*g==", 0),
        ("==https://a.b/*www.c.d*==", 0),
        ("%%https://a.b/me@c.de%% me@c.de", 2),
        ("==a me@c.de https://a.b/c==", 1),
        // in-tables/external-link--bare-twice-in-a-row
        ("a|b\n-|-\nwww.a.bc | www.a.bc|www.a.bc", 3),
    ] {
        assert_eq!(count(source), expected, "{source:?}");
    }
}

/// Where there is no room for one more, an address stays text, and the note is read on. Links are the only inlines
/// with text that can be so deep, and need a tag that switches links on again.
#[test]
fn addresses_have_a_limit() {
    let addresses = |depth: usize| {
        let start = "[a </a> ".repeat(depth);
        let note = format!("{start}*www.c.d b*{} e", "](b)".repeat(depth));
        let document = parse(&note).unwrap();
        let last = document.walk().last().unwrap();
        assert_eq!(document.source(last), " e");
        let ids = document.walk();
        ids.filter(|id| document.kind(*id) == Kind::Address).count()
    };
    assert_eq!(addresses(DEEPEST_INLINE - 1), 1);
    assert_eq!(addresses(DEEPEST_INLINE), 0);
}
