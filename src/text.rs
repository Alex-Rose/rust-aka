//! Small text helpers: URL validation, JSON strings, ETags.

use std::fmt::Write;

/// Parses user input as a WHATWG URL and returns its normalised http(s) form
/// (ASCII only: IDN hosts become punycode, other non-ASCII is percent-encoded),
/// sized exactly to its contents.
pub fn normalize_url(input: &str) -> Option<Box<str>> {
    let url = url::Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return None;
    }
    Some(url.as_str().into())
}

/// Appends `s` as a JSON string literal.
pub fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Escape '<' so a response can never close a <script> block.
            c if c < ' ' || c == '<' || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Builds a JSON object from string fields, preserving order.
pub fn json_object(fields: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(2 + fields.iter().map(|(k, v)| k.len() + v.len() + 6).sum::<usize>());
    out.push('{');
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_str(&mut out, k);
        out.push(':');
        json_str(&mut out, v);
    }
    out.push('}');
    out
}

/// FNV-1a 64-bit, used for static ETags.
pub fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Whether an If-None-Match header value matches `etag` (weak comparison).
pub fn etag_matches(if_none_match: &str, etag: &str) -> bool {
    if_none_match
        .split(',')
        .map(str::trim)
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == etag)
}

/// Whether a Host header value is safe to echo into a link.
pub fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_and_normalises_http_urls() {
        let n = |s| normalize_url(s).map(|b| b.to_string());
        assert_eq!(
            n("https://example.org/a?b=c#d").as_deref(),
            Some("https://example.org/a?b=c#d")
        );
        assert_eq!(n("  https://example.org  ").as_deref(), Some("https://example.org/"));
        assert_eq!(n("HTTPS://EXAMPLE.ORG").as_deref(), Some("https://example.org/"));
        assert_eq!(n("http:/x").as_deref(), Some("http://x/"));
        assert_eq!(
            n("https://例え.example/パス?q=ü").as_deref(),
            Some("https://xn--r8jz45g.example/%E3%83%91%E3%82%B9?q=%C3%BC")
        );
        assert_eq!(
            n("https://example.org/ü😀 x").as_deref(),
            Some("https://example.org/%C3%BC%F0%9F%98%80%20x")
        );
        // Tabs and newlines are removed by the WHATWG parser.
        assert_eq!(
            n("https://example.org/a\r\nX-Evil: 1").as_deref(),
            Some("https://example.org/aX-Evil:%201")
        );
    }

    #[test]
    fn normalised_urls_are_ascii() {
        for s in [
            "https://例え.example/パス",
            "http://example.org/\u{7f}",
            "https://example.org/\"<>`",
        ] {
            assert!(normalize_url(s).unwrap().bytes().all(|b| b.is_ascii_graphic()), "{s}");
        }
    }

    #[test]
    fn rejects_non_http() {
        for s in [
            "",
            "not a url",
            "ftp://example.org",
            "javascript:alert(1)",
            "mailto:a@b.c",
            "http://",
            "https:",
            "//example.org",
            "data:text/html,x",
            "file:///etc/hosts",
        ] {
            assert!(normalize_url(s).is_none(), "{s:?}");
        }
    }

    #[test]
    fn json_escaping() {
        assert_eq!(json_object(&[]), "{}");
        assert_eq!(json_object(&[("a", "b"), ("c", "d")]), r#"{"a":"b","c":"d"}"#);
        assert_eq!(
            json_object(&[("k", "q\"\\\n\r\t\u{1}</é😀\u{2028}")]),
            r#"{"k":"q\"\\\n\r\t\u0001\u003c/é😀\u2028"}"#
        );
    }

    #[test]
    fn fnv_known_values() {
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn etag_matching() {
        let e = "\"abc\"";
        assert!(etag_matches("\"abc\"", e));
        assert!(etag_matches("W/\"abc\"", e));
        assert!(etag_matches("\"x\", \"abc\"", e));
        assert!(etag_matches("*", e));
        assert!(!etag_matches("\"abcd\"", e));
        assert!(!etag_matches("", e));
    }

    #[test]
    fn host_validation() {
        assert!(is_valid_host("localhost:8080"));
        assert!(is_valid_host("[::1]:8080"));
        assert!(is_valid_host("s.example.com"));
        assert!(!is_valid_host(""));
        assert!(!is_valid_host("a b"));
        assert!(!is_valid_host("a\"b"));
        assert!(!is_valid_host("a/b"));
        assert!(!is_valid_host("ex@mple"));
    }
}
