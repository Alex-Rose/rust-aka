//! Route-level tests: every request goes through `App::handle`.

use crate::{app::App, config::Config};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, Response, StatusCode, body::Bytes, header};
use std::net::SocketAddr;

struct Res {
    status: StatusCode,
    headers: header::HeaderMap,
    body: Bytes,
}

impl Res {
    fn h(&self, name: impl header::AsHeaderName) -> &str {
        self.headers.get(name).map(|v| v.to_str().unwrap()).unwrap_or("")
    }
    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }
}

fn app() -> App {
    App::new(Config::default())
}

fn send(app: &App, method: Method, uri: &str, headers: &[(&str, &str)], body: &[u8]) -> Res {
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let req = b.body(Full::new(Bytes::copy_from_slice(body))).unwrap();
    let peer: SocketAddr = "127.0.0.1:1".parse().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let res: Response<_> = rt.block_on(app.handle(req, peer));
    let (parts, body) = res.into_parts();
    let body = rt.block_on(body.collect()).unwrap().to_bytes();
    Res {
        status: parts.status,
        headers: parts.headers,
        body,
    }
}

fn get(app: &App, uri: &str) -> Res {
    send(app, Method::GET, uri, &[("host", "s.example.com")], b"")
}

fn post(app: &App, body: &str) -> Res {
    send(
        app,
        Method::POST,
        "/link",
        &[("host", "s.example.com"), ("content-type", "text/plain")],
        body.as_bytes(),
    )
}

/// Creates a link and returns its id.
fn create(app: &App, url: &str) -> String {
    let r = post(app, url);
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let t = r.text();
    let i = t.rfind("example.com/").unwrap() + "example.com/".len();
    t[i..i + 5].to_owned()
}

#[test]
fn index_serves_app_html_with_etag() {
    let a = app();
    let r = get(&a, "/");
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.h(header::CONTENT_TYPE), "text/html; charset=utf-8");
    assert_eq!(r.h(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");
    assert_eq!(r.h(header::CACHE_CONTROL), "public, max-age=0");
    assert!(r.text().contains("<title>"));
    let etag = r.h(header::ETAG).to_owned();
    assert!(etag.starts_with('"'));

    let r2 = send(&a, Method::GET, "/", &[("if-none-match", &etag)], b"");
    assert_eq!(r2.status, StatusCode::NOT_MODIFIED);
    assert!(r2.body.is_empty());
    assert_eq!(r2.h(header::ETAG), etag);
    let r3 = send(
        &a,
        Method::GET,
        "/app.html",
        &[("if-none-match", &format!("W/{etag}"))],
        b"",
    );
    assert_eq!(r3.status, StatusCode::NOT_MODIFIED);
}

#[test]
fn static_files_and_types() {
    let a = app();
    for (path, ty) in [
        ("/app.html", "text/html; charset=utf-8"),
        ("/404.html", "text/html; charset=utf-8"),
        ("/simple.min.css", "text/css; charset=utf-8"),
        ("/qrcode.min.js", "text/javascript; charset=utf-8"),
        ("/Exo2-SemiBold.woff2", "font/woff2"),
        ("/favicon.ico", "image/x-icon"),
        ("/icon.png", "image/png"),
    ] {
        let r = get(&a, path);
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.h(header::CONTENT_TYPE), ty, "{path}");
        assert!(!r.body.is_empty());
    }
}

#[test]
fn head_has_length_but_no_body() {
    let a = app();
    let full = get(&a, "/app.html");
    let r = send(&a, Method::HEAD, "/app.html", &[], b"");
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.is_empty());
    assert_eq!(r.h(header::CONTENT_LENGTH), full.body.len().to_string());
    assert_eq!(send(&a, Method::HEAD, "/last", &[], b"").status, StatusCode::OK);
}

#[test]
fn last_is_empty_object_initially() {
    let r = get(&app(), "/last");
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.h(header::CONTENT_TYPE), "application/json; charset=utf-8");
    assert_eq!(r.h(header::CACHE_CONTROL), "no-store");
    assert_eq!(r.text(), "{}");
}

#[test]
fn create_then_last_then_redirect() {
    let a = app();
    let r = post(&a, "https://example.org/a?b=c#d");
    assert_eq!(r.status, StatusCode::OK);
    let t = r.text().to_owned();
    assert!(
        t.starts_with(r#"{"success":true,"message":"http://s.example.com/"#),
        "{t}"
    );
    let id = create(&a, "https://example.org/x?y=1");
    assert!(id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));

    let last = get(&a, "/last");
    assert_eq!(
        last.text(),
        format!(r#"{{"url":"https://example.org/x?y=1","aka":"http://s.example.com/{id}"}}"#)
    );

    for path in [format!("/{id}"), format!("/{id}/"), format!("/{id}?q=1")] {
        let r = get(&a, &path);
        assert_eq!(r.status, StatusCode::FOUND, "{path}");
        assert_eq!(r.h(header::LOCATION), "https://example.org/x?y=1");
        assert!(r.body.is_empty());
    }
    assert_eq!(
        get(&a, &format!("/{}", id.to_lowercase())).status,
        StatusCode::NOT_FOUND
    );
}

#[test]
fn create_response_shape() {
    let a = app();
    let r = post(&a, "https://example.org");
    let t = r.text();
    let link = &t[t.find("http://").unwrap()..][..26];
    assert_eq!(t, format!(r#"{{"success":true,"message":"{link}","link":"{link}"}}"#));
}

#[test]
fn unicode_and_control_characters_round_trip_as_ascii() {
    let a = app();
    for (input, expected) in [
        (
            "https://例え.example/パス?q=ü",
            "https://xn--r8jz45g.example/%E3%83%91%E3%82%B9?q=%C3%BC",
        ),
        (
            "https://example.org/ü😀 x",
            "https://example.org/%C3%BC%F0%9F%98%80%20x",
        ),
        ("https://example.org/a\r\nX-Evil: 1", "https://example.org/aX-Evil:%201"),
        ("  https://example.org/sp  ", "https://example.org/sp"),
    ] {
        let id = create(&a, input);
        let r = get(&a, &format!("/{id}"));
        assert_eq!(r.status, StatusCode::FOUND);
        assert_eq!(r.h(header::LOCATION), expected);
    }
}

#[test]
fn invalid_urls_are_400() {
    let a = app();
    for body in ["", "not a url", "ftp://example.org", "javascript:alert(1)", "http://"] {
        let r = post(&a, body);
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body:?}");
        assert_eq!(r.text(), r#"{"success":false,"message":"Must be a valid http(s) URL"}"#);
    }
    let r = send(&a, Method::POST, "/link", &[], &[0x68, 0x74, 0xff, 0xfe]);
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(get(&a, "/last").text(), "{}");
}

#[test]
fn body_size_limit() {
    let a = App::new(Config {
        max_url_bytes: 64,
        ..Config::default()
    });
    let ok = format!("https://example.org/{}", "a".repeat(64 - 20));
    assert_eq!(ok.len(), 64);
    assert_eq!(post(&a, &ok).status, StatusCode::OK);
    let r = post(&a, &format!("{ok}a"));
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.text(), r#"{"success":false,"message":"URL is too long"}"#);
    // Declared length is rejected before reading.
    let r = send(&a, Method::POST, "/link", &[("content-length", "100000")], b"");
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn not_found_cases() {
    let a = app();
    for p in [
        "/NOPE1",
        "/link",
        "/nope/deeper",
        "/%E4%BE%8B",
        "/ABCDEF",
        "/../Cargo.toml",
        "/index.js",
    ] {
        let r = get(&a, p);
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{p}");
        assert!(r.text().contains("404"), "{p}");
        assert_eq!(r.h(header::CONTENT_TYPE), "text/html; charset=utf-8");
    }
    for m in [Method::PUT, Method::DELETE, Method::PATCH] {
        let r = send(&a, m.clone(), "/link", &[], b"");
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{m}");
        assert_eq!(r.h(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");
    }
    assert_eq!(
        send(&a, Method::POST, "/other", &[], b"https://example.org").status,
        StatusCode::NOT_FOUND
    );
}

#[test]
fn preflight() {
    let r = send(
        &app(),
        Method::OPTIONS,
        "/link",
        &[
            ("origin", "http://x.test"),
            ("access-control-request-method", "POST"),
            ("access-control-request-headers", "content-type"),
        ],
        b"",
    );
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(r.h(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");
    assert_eq!(r.h(header::ACCESS_CONTROL_ALLOW_METHODS), "GET, HEAD, POST");
    assert_eq!(r.h(header::ACCESS_CONTROL_ALLOW_HEADERS), "Content-Type");
}

#[test]
fn base_url_from_config_or_host() {
    let a = App::new(Config {
        base_url: Some("https://s.example.net/x".into()),
        ..Config::default()
    });
    assert!(
        post(&a, "https://example.org")
            .text()
            .contains("\"https://s.example.net/x/")
    );

    let a = app();
    let r = send(
        &a,
        Method::POST,
        "/link",
        &[("host", "evil\"host")],
        b"https://example.org",
    );
    assert!(r.text().contains("\"http://localhost/"), "{}", r.text());
    let r = send(&a, Method::POST, "/link", &[], b"https://example.org");
    assert!(r.text().contains("\"http://localhost/"));
    let r = send(
        &a,
        Method::POST,
        "/link",
        &[("host", "127.0.0.1:8080")],
        b"https://example.org",
    );
    assert!(r.text().contains("\"http://127.0.0.1:8080/"));
}

#[test]
fn eviction_is_visible_through_routes() {
    let a = App::new(Config {
        max_links: 2,
        ..Config::default()
    });
    let first = create(&a, "https://example.org/1");
    create(&a, "https://example.org/2");
    create(&a, "https://example.org/3");
    assert_eq!(get(&a, &format!("/{first}")).status, StatusCode::NOT_FOUND);
}
