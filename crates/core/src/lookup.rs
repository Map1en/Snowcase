use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use snowcase_booth::{Card, FetchError, Listing};
use snowcase_store::ItemId;
use unicode_normalization::UnicodeNormalization;

use crate::library::Picture;

mod session;

pub use session::{Halt, Looked, PageRead, Session, fetch_covers, fetch_listing, fetch_picture};

pub(crate) const RULES: i32 = 2;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Confirmed,
    Candidates,
    Compared,
    NotFound,
    NeedsLogin,
    Gone,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Candidates => "candidates",
            Self::Compared => "compared",
            Self::NotFound => "not_found",
            Self::NeedsLogin => "needs_login",
            Self::Gone => "gone",
            Self::Failed => "failed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Confirmed, Self::Candidates, Self::Compared, Self::NotFound, Self::NeedsLogin, Self::Gone, Self::Failed]
            .into_iter()
            .find(|status| status.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookupState {
    pub title: String,
    pub rules: i32,
    pub status: Status,
    pub candidates: Vec<Card>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LookupSummary {
    pub maybe: usize,
    pub not_found: usize,
    pub needs_login: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub item_id: ItemId,
    pub title: String,
    pub queries: Vec<String>,
    pub shop: Option<String>,
    pub hint: Option<u64>,
    pub purchased: bool,
    pub files: Vec<String>,
    pub others: Vec<Card>,
}

impl Lookup {
    pub fn key(&self) -> String {
        format!("{}\n{}\n{}", self.title, self.queries.join("\n"), self.hint.unwrap_or_default())
    }

    pub(crate) fn same_shop_first(&self, mut cards: Vec<Card>) -> Vec<Card> {
        let own = self.shop.as_deref().map(loose).filter(|shop| !shop.is_empty());
        cards.sort_by_key(|card| own.as_ref() != Some(&loose(&card.shop)));
        cards
    }

    pub(crate) fn confirms(&self, listing: &Listing) -> bool {
        listing.files.iter().any(|remote| self.files.iter().any(|local| same_download(local, remote)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupResult {
    Confirmed { listing: Box<Listing>, cover: Option<Picture>, small: Option<Picture> },
    Candidates(Vec<Card>),
    Compared(Vec<Card>),
    NotFound,
    NeedsLogin,
    Gone,
    Failed,
}

impl LookupResult {
    pub fn status(&self) -> Status {
        match self {
            Self::Confirmed { .. } => Status::Confirmed,
            Self::Candidates(_) => Status::Candidates,
            Self::Compared(_) => Status::Compared,
            Self::NotFound => Status::NotFound,
            Self::NeedsLogin => Status::NeedsLogin,
            Self::Gone => Status::Gone,
            Self::Failed => Status::Failed,
        }
    }
}

pub fn take_next(pending: &mut Vec<Lookup>, asked: &[ItemId], shown: &[ItemId]) -> Option<Lookup> {
    let mut rank: HashMap<ItemId, usize> = HashMap::new();
    for (ix, id) in asked.iter().chain(shown).enumerate() {
        rank.entry(*id).or_insert(ix);
    }
    let next = (0..pending.len()).min_by_key(|ix| {
        let lookup = &pending[*ix];
        let later = !lookup.others.is_empty() && !asked.contains(&lookup.item_id);
        (later, !lookup.purchased, rank.get(&lookup.item_id).copied().unwrap_or(usize::MAX), *ix)
    })?;
    Some(pending.remove(next))
}

static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(zip|unitypackage|7z|rar)$").unwrap());
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(^|[\s_.\-])(ver|v)?\.?\d+([._]\d+)+[a-z]?(\b|$)").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[\s_\-])\d{6,8}(\b|$)").unwrap());
static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z])([A-Z])").unwrap());
static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s_.\-]+").unwrap());
static TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[_\- ]?v?\d+(\.\d+)+.*$").unwrap());

pub(crate) fn loose(text: &str) -> String {
    text.nfkc().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

pub(crate) fn query_of(title: &str) -> Option<String> {
    let text = EXTENSION.replace(title.trim(), "");
    let text = VERSION.replace_all(&text, " ");
    let text = DATE.replace_all(&text, " ");
    let text = CAMEL.replace_all(&text, "$1 $2");
    let text = SEPARATORS.replace_all(&text, " ");
    let text = text.trim();
    let key = loose(text);
    (key.chars().count() >= 3 && !key.chars().all(|c| c.is_ascii_digit())).then(|| text.to_owned())
}

pub(crate) fn download_name(name: &str) -> Option<&str> {
    name.rsplit(['/', '\\']).next().filter(|name| EXTENSION.is_match(name))
}

pub(crate) fn download_key(name: &str) -> Option<String> {
    let name = EXTENSION.replace(download_name(name)?, "");
    let name = TAIL.replace(&name, "");
    let name = DATE.replace_all(&name, "");
    Some(loose(&name)).filter(|key| key.chars().count() >= 3)
}

fn same_download(local: &str, remote: &str) -> bool {
    download_key(local).is_some_and(|local| download_key(remote) == Some(local))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Continue,
    Retry(Duration),
    Skip(Status),
    Halt(Halt, Duration),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Throttle {
    interval: Duration,
    floor: Duration,
    streak: u32,
    busy: u32,
    forbidden: u32,
    unreachable: u32,
    sent: u64,
}

const MAX_INTERVAL: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);
const RETRY_WAIT: Duration = Duration::from_secs(10);
const OFFLINE_WAIT: Duration = Duration::from_secs(60);
const RETRIES: u32 = 2;

impl Throttle {
    fn new(start: Duration, floor: Duration) -> Self {
        Self { interval: start, floor, streak: 0, busy: 0, forbidden: 0, unreachable: 0, sent: 0 }
    }

    fn wait(&mut self) -> Duration {
        self.sent += 1;
        let quarter = self.interval / 4;
        let step = (self.sent.wrapping_mul(7919) % 5) as u32;
        self.interval - quarter + quarter * step / 2
    }

    fn record(&mut self, reply: Result<(), &FetchError>) -> Next {
        if !matches!(reply, Err(FetchError::Status { code: 403, .. })) {
            self.forbidden = 0;
        }
        if !matches!(reply, Err(FetchError::Status { code: 500.., .. } | FetchError::Network(_))) {
            self.unreachable = 0;
        }
        match reply {
            Ok(()) => {
                self.busy = 0;
                self.streak += 1;
                if self.streak.is_multiple_of(20) {
                    self.interval = self.interval.saturating_sub(Duration::from_millis(100)).max(self.floor);
                }
                Next::Continue
            }
            Err(FetchError::Status { code: 404, .. }) => Next::Skip(Status::Gone),
            Err(FetchError::Status { code: 429, retry_after }) => {
                self.streak = 0;
                self.busy += 1;
                self.interval = (self.interval * 2).min(MAX_INTERVAL);
                if self.busy >= 3 {
                    return Next::Halt(Halt::Busy, DAY);
                }
                let backoff = Duration::from_secs(30) * 2u32.pow(self.busy - 1);
                Next::Retry(retry_after.map_or(backoff, Duration::from_secs).min(MAX_BACKOFF))
            }
            Err(FetchError::Status { code: 403, .. }) => {
                self.streak = 0;
                self.forbidden += 1;
                if self.forbidden >= 2 {
                    Next::Halt(Halt::Refused, DAY)
                } else {
                    Next::Skip(Status::NeedsLogin)
                }
            }
            Err(FetchError::Status { code: 500.., .. } | FetchError::Network(_)) => {
                self.streak = 0;
                self.unreachable += 1;
                if self.unreachable <= RETRIES {
                    Next::Retry(RETRY_WAIT)
                } else if self.unreachable == RETRIES + 1 {
                    Next::Skip(Status::Failed)
                } else {
                    Next::Halt(Halt::Offline, OFFLINE_WAIT)
                }
            }
            Err(FetchError::Status { .. }) => {
                self.streak = 0;
                Next::Skip(Status::Failed)
            }
        }
    }
}

#[cfg(test)]
mod tests;
