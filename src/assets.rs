//! Static files embedded in the binary.

use crate::text::fnv1a64;
use hyper::header::HeaderValue;

macro_rules! files {
    ($($name:literal => $ty:literal),* $(,)?) => {
        &[$(($name, $ty, include_bytes!(concat!("../static/", $name)))),*]
    };
}

static FILES: &[(&str, &str, &[u8])] = files! {
    "app.html" => "text/html; charset=utf-8",
    "404.html" => "text/html; charset=utf-8",
    "simple.min.css" => "text/css; charset=utf-8",
    "qrcode.min.js" => "text/javascript; charset=utf-8",
    "Exo2-SemiBold.woff2" => "font/woff2",
    "favicon.ico" => "image/x-icon",
    "icon.png" => "image/png",
};

pub struct Asset {
    pub name: &'static str,
    pub body: &'static [u8],
    pub content_type: HeaderValue,
    pub etag: HeaderValue,
}

pub struct Assets(Box<[Asset]>);

impl Assets {
    pub fn new() -> Self {
        Self(
            FILES
                .iter()
                .map(|&(name, ty, body)| Asset {
                    name,
                    body,
                    content_type: HeaderValue::from_static(ty),
                    etag: HeaderValue::try_from(format!("\"{:016x}\"", fnv1a64(body))).expect("hex is a valid header"),
                })
                .collect(),
        )
    }

    pub fn get(&self, name: &str) -> Option<&Asset> {
        self.0.iter().find(|a| a.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_files_present_and_distinct() {
        let a = Assets::new();
        for &(name, _, body) in FILES {
            let asset = a.get(name).unwrap();
            assert!(!body.is_empty(), "{name} is empty");
            assert_eq!(asset.etag.to_str().unwrap().len(), 18);
        }
        let mut tags: Vec<_> = FILES.iter().map(|f| a.get(f.0).unwrap().etag.clone()).collect();
        tags.sort();
        tags.dedup();
        assert_eq!(tags.len(), FILES.len());
    }

    #[test]
    fn unknown_names() {
        let a = Assets::new();
        for n in ["", "index.js", "../Cargo.toml", "APP.HTML", "static/app.html"] {
            assert!(a.get(n).is_none(), "{n}");
        }
    }
}
