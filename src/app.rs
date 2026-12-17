//! Routing and request handlers.

use crate::{
    assets::{Asset, Assets},
    config::Config,
    store::{self, Store},
    text,
};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body as _, Bytes},
    header::{self, HeaderMap, HeaderValue},
};
use std::{
    cell::RefCell,
    io::Write,
    net::{IpAddr, SocketAddr},
    time::Instant,
};

pub type Body = Full<Bytes>;
type BoxError = Box<dyn std::error::Error + Send + Sync>;

const JSON: HeaderValue = HeaderValue::from_static("application/json; charset=utf-8");
const TEXT: HeaderValue = HeaderValue::from_static("text/plain; charset=utf-8");
const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");
const INVALID_URL: &str = "Must be a valid http(s) URL";

pub struct App {
    pub config: Config,
    store: RefCell<Store>,
    assets: Assets,
}

impl App {
    pub fn new(config: Config) -> Self {
        let store = RefCell::new(Store::new(config.max_links, config.max_store_bytes));
        Self {
            config,
            store,
            assets: Assets::new(),
        }
    }

    /// Handles one request and writes an access log line.
    pub async fn handle<B>(&self, req: Request<B>, peer: SocketAddr) -> Response<Body>
    where
        B: hyper::body::Body<Data = Bytes>,
        B::Error: Into<BoxError>,
    {
        let start = Instant::now();
        let method = req.method().clone();
        let uri = req.uri().clone();
        let client = client_ip(req.headers(), peer);

        let mut res = self.route(req).await;

        let len = res.body().size_hint().exact().unwrap_or(0);
        let h = res.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        if method == Method::HEAD {
            h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            *res.body_mut() = Body::default();
        }

        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let _ = writeln!(
            std::io::stdout().lock(),
            "{} - {method} {uri} HTTP/1.1 {} {len} - {ms:.3} ms",
            client,
            res.status().as_u16()
        );
        res
    }

    async fn route<B>(&self, req: Request<B>) -> Response<Body>
    where
        B: hyper::body::Body<Data = Bytes>,
        B::Error: Into<BoxError>,
    {
        let path = req.uri().path();
        // Like Express: one trailing slash is ignored.
        let path = if path.len() > 1 {
            path.strip_suffix('/').unwrap_or(path)
        } else {
            path
        };

        match *req.method() {
            Method::OPTIONS => preflight(),
            Method::POST if path == "/link" => self.create(req).await,
            Method::GET | Method::HEAD => match path {
                "/" => self.asset(self.assets.get("app.html").expect("app.html embedded"), req.headers()),
                "/last" => self.last(req.headers()),
                _ => {
                    let name = &path[1..];
                    if let Some(a) = self.assets.get(name) {
                        self.asset(a, req.headers())
                    } else {
                        store::parse_id(name)
                            .and_then(|id| self.redirect(&id))
                            .unwrap_or_else(|| self.not_found_page())
                    }
                }
            },
            _ => response(StatusCode::NOT_FOUND, TEXT, Bytes::from_static(b"Not Found")),
        }
    }

    fn asset(&self, a: &Asset, headers: &HeaderMap) -> Response<Body> {
        let fresh = headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| text::etag_matches(v, a.etag.to_str().unwrap_or_default()));
        let mut res = if fresh {
            let mut r = Response::new(Body::default());
            *r.status_mut() = StatusCode::NOT_MODIFIED;
            r
        } else {
            response(StatusCode::OK, a.content_type.clone(), Bytes::from_static(a.body))
        };
        let h = res.headers_mut();
        h.insert(header::ETAG, a.etag.clone());
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=0"));
        res
    }

    fn not_found_page(&self) -> Response<Body> {
        let a = self.assets.get("404.html").expect("404.html embedded");
        response(
            StatusCode::NOT_FOUND,
            a.content_type.clone(),
            Bytes::from_static(a.body),
        )
    }

    fn redirect(&self, id: &store::Id) -> Option<Response<Body>> {
        let store = self.store.borrow();
        let location = HeaderValue::from_str(store.get(id)?).ok()?;
        let mut res = Response::new(Body::default());
        *res.status_mut() = StatusCode::FOUND;
        res.headers_mut().insert(header::LOCATION, location);
        Some(res)
    }

    fn last(&self, headers: &HeaderMap) -> Response<Body> {
        let body = match self.store.borrow().last() {
            Some((id, url)) => {
                let aka = format!("{}/{}", self.base_url(headers), store::id_str(id));
                text::json_object(&[("url", url), ("aka", &aka)])
            }
            None => "{}".to_owned(),
        };
        json(StatusCode::OK, body)
    }

    async fn create<B>(&self, req: Request<B>) -> Response<Body>
    where
        B: hyper::body::Body<Data = Bytes>,
        B::Error: Into<BoxError>,
    {
        let max = self.config.max_url_bytes;
        let declared = req
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        if declared.is_some_and(|n| n > max as u64) {
            return failure(StatusCode::PAYLOAD_TOO_LARGE, "URL is too long");
        }
        let base = self.base_url(req.headers());

        let body = match tokio::time::timeout(self.config.timeout, Limited::new(req.into_body(), max).collect()).await {
            Err(_) => return failure(StatusCode::REQUEST_TIMEOUT, "Request timed out"),
            Ok(Err(e)) if e.downcast_ref::<LengthLimitError>().is_some() => {
                return failure(StatusCode::PAYLOAD_TOO_LARGE, "URL is too long");
            }
            Ok(Err(_)) => return failure(StatusCode::BAD_REQUEST, INVALID_URL),
            Ok(Ok(c)) => c.to_bytes(),
        };
        let Some(url) = std::str::from_utf8(&body).ok().and_then(text::normalize_url) else {
            return failure(StatusCode::BAD_REQUEST, INVALID_URL);
        };
        drop(body);

        let Some(id) = self.store.borrow_mut().insert(url, store::random_id) else {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not create a link, please try again",
            );
        };
        let link = format!("{base}/{}", store::id_str(&id));
        let _ = writeln!(std::io::stdout().lock(), "Link created: {link}");
        let mut body = String::with_capacity(48 + 2 * link.len());
        body.push_str(r#"{"success":true,"message":"#);
        text::json_str(&mut body, &link);
        body.push_str(r#","link":"#);
        text::json_str(&mut body, &link);
        body.push('}');
        json(StatusCode::OK, body)
    }

    /// Base for short links: AKA_BASE_URL, else the request's Host header.
    fn base_url(&self, headers: &HeaderMap) -> String {
        if let Some(b) = &self.config.base_url {
            return b.clone();
        }
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .filter(|h| text::is_valid_host(h))
            .unwrap_or("localhost");
        format!("http://{host}")
    }
}

/// The address to log for a request. Behind a local reverse proxy (loopback
/// peer), the rightmost `X-Forwarded-For` entry is the client address the
/// proxy itself appended; entries further left come from the client and can
/// be forged, so they are ignored. Remote peers' headers are never trusted.
fn client_ip(headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
    if !peer.ip().is_loopback() {
        return peer.ip();
    }
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(str::trim)
        .and_then(|s| {
            s.parse::<IpAddr>()
                .ok()
                .or_else(|| s.parse::<SocketAddr>().ok().map(|a| a.ip()))
        })
        .unwrap_or(peer.ip())
}

fn response(status: StatusCode, content_type: HeaderValue, body: Bytes) -> Response<Body> {
    let mut res = Response::new(Full::new(body));
    *res.status_mut() = status;
    res.headers_mut().insert(header::CONTENT_TYPE, content_type);
    res
}

fn json(status: StatusCode, body: String) -> Response<Body> {
    let mut res = response(status, JSON, Bytes::from(body));
    res.headers_mut().insert(header::CACHE_CONTROL, NO_STORE);
    res
}

fn failure(status: StatusCode, message: &str) -> Response<Body> {
    let mut body = String::from(r#"{"success":false,"message":"#);
    text::json_str(&mut body, message);
    body.push('}');
    json(status, body)
}

fn preflight() -> Response<Body> {
    let mut res = Response::new(Body::default());
    *res.status_mut() = StatusCode::NO_CONTENT;
    let h = res.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, POST"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("86400"));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(xff: &[&str], peer: &str) -> String {
        let mut h = HeaderMap::new();
        for v in xff {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        client_ip(&h, peer.parse().unwrap()).to_string()
    }

    #[test]
    fn forwarded_for_trusted_only_from_loopback() {
        assert_eq!(ip(&["203.0.113.7"], "127.0.0.1:5000"), "203.0.113.7");
        assert_eq!(ip(&["2001:db8::1"], "[::1]:5000"), "2001:db8::1");
        assert_eq!(ip(&["203.0.113.7"], "198.51.100.2:5000"), "198.51.100.2");
        assert_eq!(ip(&[], "127.0.0.1:5000"), "127.0.0.1");
    }

    #[test]
    fn forwarded_for_uses_rightmost_entry() {
        // A client-forged first entry is ignored; the proxy appended the last one.
        assert_eq!(ip(&["192.0.2.66, 203.0.113.7"], "127.0.0.1:1"), "203.0.113.7");
        assert_eq!(ip(&["192.0.2.66", "203.0.113.7"], "127.0.0.1:1"), "203.0.113.7");
    }

    #[test]
    fn forwarded_for_odd_values() {
        assert_eq!(ip(&["203.0.113.7:4711"], "127.0.0.1:1"), "203.0.113.7");
        assert_eq!(ip(&["[2001:db8::1]:4711"], "127.0.0.1:1"), "2001:db8::1");
        assert_eq!(ip(&["unknown"], "127.0.0.1:1"), "127.0.0.1");
        assert_eq!(ip(&["192.0.2.4, "], "127.0.0.1:1"), "127.0.0.1");
        assert_eq!(ip(&["evil\"stuff"], "127.0.0.1:1"), "127.0.0.1");
    }
}
