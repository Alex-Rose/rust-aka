//! Bounded in-memory link store. Oldest links are evicted first when either
//! the link count or the total URL bytes would exceed the configured limits.

use std::collections::{HashMap, VecDeque};

pub const ID_LEN: usize = 5;
pub type Id = [u8; ID_LEN];

const ALPHABET: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// Attempts to find an unused id before giving up.
const MAX_ATTEMPTS: usize = 16;

/// A random id from the OS CSPRNG, uniform over the alphabet.
pub fn random_id() -> Id {
    id_from(|buf| getrandom::fill(buf).expect("OS random source unavailable"))
}

/// Builds an id by rejection sampling, so every character is equally likely.
pub fn id_from(mut fill: impl FnMut(&mut [u8])) -> Id {
    // 252 = 7 * 36: bytes >= 252 would bias the first 4 characters.
    let mut id = [0u8; ID_LEN];
    let mut n = 0;
    let mut buf = [0u8; 16];
    while n < ID_LEN {
        fill(&mut buf);
        for &b in buf.iter().filter(|&&b| b < 252) {
            id[n] = ALPHABET[(b % 36) as usize];
            n += 1;
            if n == ID_LEN {
                break;
            }
        }
    }
    id
}

/// Parses a path segment as an id without allocating.
pub fn parse_id(s: &str) -> Option<Id> {
    let b: Id = s.as_bytes().try_into().ok()?;
    b.iter().all(|c| ALPHABET.contains(c)).then_some(b)
}

pub fn id_str(id: &Id) -> &str {
    // Ids only ever contain ALPHABET bytes, which are ASCII.
    std::str::from_utf8(id).expect("ids are ASCII")
}

pub struct Store {
    links: HashMap<Id, Box<str>>,
    order: VecDeque<Id>,
    bytes: usize,
    last: Option<Id>,
    max_links: usize,
    max_bytes: usize,
}

impl Store {
    pub fn new(max_links: usize, max_bytes: usize) -> Self {
        // Start small; growth is bounded by max_links.
        let initial = max_links.min(64);
        Self {
            links: HashMap::with_capacity(initial),
            order: VecDeque::with_capacity(initial),
            bytes: 0,
            last: None,
            max_links,
            max_bytes,
        }
    }

    pub fn get(&self, id: &Id) -> Option<&str> {
        self.links.get(id).map(|s| &**s)
    }

    pub fn last(&self) -> Option<(&Id, &str)> {
        let id = self.last.as_ref()?;
        Some((id, self.get(id)?))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.links.len()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Stores `url` under a fresh id. Returns `None` if no free id was found
    /// or the URL alone is larger than the byte budget.
    pub fn insert(&mut self, url: Box<str>, mut next_id: impl FnMut() -> Id) -> Option<Id> {
        if url.len() > self.max_bytes {
            return None;
        }
        let id = (0..MAX_ATTEMPTS)
            .map(|_| next_id())
            .find(|id| !self.links.contains_key(id))?;
        while self.links.len() >= self.max_links || self.bytes + url.len() > self.max_bytes {
            self.evict_oldest();
        }
        self.bytes += url.len();
        self.links.insert(id, url);
        self.order.push_back(id);
        self.last = Some(id);
        Some(id)
    }

    fn evict_oldest(&mut self) {
        let Some(old) = self.order.pop_front() else { return };
        if let Some(url) = self.links.remove(&old) {
            self.bytes -= url.len();
        }
        if self.last == Some(old) {
            self.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(ids: &[&str]) -> impl FnMut() -> Id {
        let mut v: Vec<Id> = ids.iter().map(|s| parse_id(s).unwrap()).collect();
        v.reverse();
        move || v.pop().expect("ran out of ids")
    }

    #[test]
    fn id_alphabet_and_length() {
        for _ in 0..1000 {
            let id = random_id();
            assert!(parse_id(id_str(&id)).is_some());
        }
    }

    #[test]
    fn id_rejects_biased_bytes() {
        // 252..=255 must be skipped; 0 -> 'A', 35 -> '9', 36 -> 'A', 251 -> '9'.
        let mut calls = 0;
        let id = id_from(|buf| {
            calls += 1;
            buf.fill(255);
            if calls == 2 {
                buf[..5].copy_from_slice(&[0, 35, 252, 36, 251]);
                buf[5] = 1;
            }
        });
        assert_eq!(&id, b"A9A9B");
        assert_eq!(calls, 2);
    }

    #[test]
    fn parse_id_rules() {
        assert!(parse_id("AB12Z").is_some());
        assert!(parse_id("ab12z").is_none());
        assert!(parse_id("AB12").is_none());
        assert!(parse_id("AB12ZZ").is_none());
        assert!(parse_id("AB-2Z").is_none());
        assert!(parse_id("ÀB12").is_none());
    }

    #[test]
    fn insert_get_last() {
        let mut s = Store::new(10, 1000);
        assert!(s.last().is_none());
        let a = s.insert("https://a.example/".into(), seq(&["AAAAA"])).unwrap();
        let b = s.insert("https://b.example/".into(), seq(&["BBBBB"])).unwrap();
        assert_eq!(s.get(&a), Some("https://a.example/"));
        assert_eq!(s.last(), Some((&b, "https://b.example/")));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn retries_on_collision_and_gives_up() {
        let mut s = Store::new(10, 1000);
        s.insert("x".into(), seq(&["AAAAA"])).unwrap();
        let id = s.insert("y".into(), seq(&["AAAAA", "AAAAA", "CCCCC"])).unwrap();
        assert_eq!(id_str(&id), "CCCCC");
        let mut always_a = seq(&["AAAAA"; MAX_ATTEMPTS]);
        assert!(s.insert("z".into(), &mut always_a).is_none());
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn evicts_oldest_by_count() {
        let mut s = Store::new(2, 1000);
        let a = s.insert("a".into(), seq(&["AAAAA"])).unwrap();
        let b = s.insert("b".into(), seq(&["BBBBB"])).unwrap();
        let c = s.insert("c".into(), seq(&["CCCCC"])).unwrap();
        assert!(s.get(&a).is_none());
        assert_eq!(s.get(&b), Some("b"));
        assert_eq!(s.get(&c), Some("c"));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn evicts_oldest_by_bytes() {
        let mut s = Store::new(100, 10);
        s.insert("aaaa".into(), seq(&["AAAAA"])).unwrap();
        s.insert("bbbb".into(), seq(&["BBBBB"])).unwrap();
        assert_eq!(s.bytes(), 8);
        s.insert("cccccc".into(), seq(&["CCCCC"])).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s.bytes(), 10);
        assert!(s.get(&parse_id("AAAAA").unwrap()).is_none());
        // A URL bigger than the whole budget is refused without evicting.
        assert!(s.insert("x".repeat(11).into(), seq(&["DDDDD"])).is_none());
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn bounded_under_churn() {
        let mut s = Store::new(50, 10_000);
        for _ in 0..5000 {
            s.insert("https://example.com/xyz".into(), random_id).unwrap();
            assert!(s.len() <= 50 && s.bytes() <= 10_000);
        }
        assert!(s.last().is_some());
    }
}
