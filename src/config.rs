//! Configuration from environment variables.

use std::{net::SocketAddr, time::Duration};

#[derive(Debug, Clone)]
pub struct Config {
    /// Address to listen on (`AKA_LISTEN`).
    pub listen: SocketAddr,
    /// Public base of short links, without trailing slash (`AKA_BASE_URL`).
    /// When unset, `http://<Host header>` of each request is used.
    pub base_url: Option<String>,
    /// Maximum number of stored links (`AKA_MAX_LINKS`).
    pub max_links: usize,
    /// Maximum total bytes of stored target URLs (`AKA_MAX_STORE_BYTES`).
    pub max_store_bytes: usize,
    /// Maximum size of a POST /link body (`AKA_MAX_URL_BYTES`).
    pub max_url_bytes: usize,
    /// Maximum simultaneous connections (`AKA_MAX_CONNECTIONS`).
    pub max_connections: usize,
    /// Timeout for reading request headers and bodies (`AKA_TIMEOUT_SECS`).
    pub timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            base_url: None,
            max_links: 10_000,
            max_store_bytes: 8 * 1024 * 1024,
            max_url_bytes: 8 * 1024,
            max_connections: 256,
            timeout: Duration::from_secs(10),
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let mut c = Self::default();
        let var = |k: &str| get(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());

        if let Some(v) = var("AKA_LISTEN") {
            c.listen = v
                .parse()
                .map_err(|_| format!("AKA_LISTEN: invalid socket address {v:?}"))?;
        }
        if let Some(v) = var("AKA_BASE_URL") {
            let u = url::Url::parse(&v).map_err(|e| format!("AKA_BASE_URL: {e}"))?;
            if !matches!(u.scheme(), "http" | "https") || u.query().is_some() || u.fragment().is_some() {
                return Err("AKA_BASE_URL: must be an http(s) URL without query or fragment".into());
            }
            c.base_url = Some(u.as_str().trim_end_matches('/').to_owned());
        }
        c.max_links = number(&var, "AKA_MAX_LINKS", c.max_links)?;
        c.max_store_bytes = number(&var, "AKA_MAX_STORE_BYTES", c.max_store_bytes)?;
        c.max_url_bytes = number(&var, "AKA_MAX_URL_BYTES", c.max_url_bytes)?;
        c.max_connections = number(&var, "AKA_MAX_CONNECTIONS", c.max_connections)?;
        c.timeout = Duration::from_secs(number(&var, "AKA_TIMEOUT_SECS", 10)? as u64);

        if c.max_url_bytes > c.max_store_bytes {
            return Err("AKA_MAX_URL_BYTES must not exceed AKA_MAX_STORE_BYTES".into());
        }
        if c.max_connections > tokio::sync::Semaphore::MAX_PERMITS {
            return Err("AKA_MAX_CONNECTIONS is too large".into());
        }
        Ok(c)
    }
}

fn number(var: &impl Fn(&str) -> Option<String>, key: &str, default: usize) -> Result<usize, String> {
    match var(key) {
        None => Ok(default),
        Some(v) => match v.parse::<usize>() {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(format!("{key}: expected a positive integer, got {v:?}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = load(&[]).unwrap();
        assert_eq!(c.listen.to_string(), "127.0.0.1:8080");
        assert_eq!(c.base_url, None);
        assert_eq!(c.max_links, 10_000);
        assert_eq!(c.max_url_bytes, 8192);
        assert_eq!(c.timeout, Duration::from_secs(10));
    }

    #[test]
    fn overrides() {
        let c = load(&[
            ("AKA_LISTEN", "127.0.0.1:9000"),
            ("AKA_BASE_URL", "https://s.example.com/"),
            ("AKA_MAX_LINKS", " 5 "),
            ("AKA_TIMEOUT_SECS", "3"),
        ])
        .unwrap();
        assert_eq!(c.listen.to_string(), "127.0.0.1:9000");
        assert_eq!(c.base_url.as_deref(), Some("https://s.example.com"));
        assert_eq!(c.max_links, 5);
        assert_eq!(c.timeout, Duration::from_secs(3));
    }

    #[test]
    fn base_url_with_path_keeps_path() {
        let c = load(&[("AKA_BASE_URL", "https://example.com/s/")]).unwrap();
        assert_eq!(c.base_url.as_deref(), Some("https://example.com/s"));
    }

    #[test]
    fn empty_values_mean_default() {
        assert_eq!(load(&[("AKA_MAX_LINKS", "")]).unwrap().max_links, 10_000);
    }

    #[test]
    fn rejects_bad_values() {
        assert!(load(&[("AKA_LISTEN", "nope")]).is_err());
        assert!(load(&[("AKA_BASE_URL", "ftp://example.com")]).is_err());
        assert!(load(&[("AKA_BASE_URL", "https://example.com/?q")]).is_err());
        assert!(load(&[("AKA_MAX_LINKS", "0")]).is_err());
        assert!(load(&[("AKA_MAX_LINKS", "-1")]).is_err());
        assert!(load(&[("AKA_MAX_URL_BYTES", "100"), ("AKA_MAX_STORE_BYTES", "10")]).is_err());
    }
}
