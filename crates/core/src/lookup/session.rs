use std::collections::{HashMap, HashSet};
use std::time::Duration;

use snowcase_booth::{self as booth, Card, FetchError, Fetched, Listing};

use super::{Lookup, LookupResult, Next, RETRIES, Status, Throttle};
use crate::library::Picture;
use crate::web::Web;

const CANDIDATES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Busy,
    Refused,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    pub result: Option<LookupResult>,
    pub halt: Option<(Halt, Duration)>,
}

impl Looked {
    pub fn has_failed(&self) -> bool {
        self.halt.is_none() && self.result.as_ref().is_none_or(|result| result.status() == Status::Failed)
    }

    pub fn second_round(&self, lookup: &Lookup) -> Option<Lookup> {
        match &self.result {
            Some(LookupResult::Candidates(cards)) if cards.len() > 1 => Some(Lookup { others: cards.clone(), ..lookup.clone() }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageRead {
    Listed(Box<Listing>),
    Gone,
    Unread,
    Halted(Halt, Duration),
}

enum Failure {
    Skip(Status),
    Keep,
    Halt(Halt, Duration),
}

pub struct Session<W> {
    web: W,
    throttle: Throttle,
    pictures: Duration,
    searches: HashMap<String, Vec<Card>>,
    listings: HashMap<u64, Result<Listing, Status>>,
}

impl<W: Web> Session<W> {
    pub fn new(web: W, start: Duration, floor: Duration, pictures: Duration) -> Self {
        Self { web, throttle: Throttle::new(start, floor), pictures, searches: HashMap::new(), listings: HashMap::new() }
    }

    pub async fn look_up(&mut self, lookup: &Lookup) -> Looked {
        let found = if lookup.others.is_empty() { self.find(lookup).await } else { self.compare_others(lookup).await };
        match found {
            Ok(result) => Looked { result: Some(result), halt: None },
            Err(Failure::Skip(status)) => Looked { result: Some(skipped(status)), halt: None },
            Err(Failure::Keep) => Looked { result: None, halt: None },
            Err(Failure::Halt(halt, wait)) => {
                let refused = halt == Halt::Refused && !lookup.others.is_empty();
                Looked { result: refused.then(|| LookupResult::Compared(lookup.others.clone())), halt: Some((halt, wait)) }
            }
        }
    }

    pub async fn read_page(&mut self, product: u64) -> PageRead {
        match self.listing(product).await {
            Ok(listing) => PageRead::Listed(Box::new(listing)),
            Err(Failure::Skip(Status::Gone)) => PageRead::Gone,
            Err(Failure::Skip(_) | Failure::Keep) => PageRead::Unread,
            Err(Failure::Halt(halt, wait)) => PageRead::Halted(halt, wait),
        }
    }

    async fn request(&mut self, url: String) -> Result<Vec<u8>, Failure> {
        for _ in 0..=RETRIES {
            let wait = self.throttle.wait();
            self.web.pause(wait).await;
            let reply = self.web.get(url.clone(), false).await;
            match self.throttle.record(reply.as_ref().map(|_| ())) {
                Next::Continue => return reply.map(|fetched| fetched.bytes).map_err(|_| Failure::Skip(Status::Failed)),
                Next::Retry(wait) => self.web.pause(wait).await,
                Next::Skip(status) => return Err(Failure::Skip(status)),
                Next::Halt(halt, wait) => return Err(Failure::Halt(halt, wait)),
            }
        }
        Err(Failure::Skip(Status::Failed))
    }

    async fn listing(&mut self, id: u64) -> Result<Listing, Failure> {
        if let Some(known) = self.listings.get(&id) {
            return known.clone().map_err(Failure::Skip);
        }
        let read = match self.request(booth::listing_url(id)).await {
            Ok(bytes) => booth::parse_listing(&String::from_utf8_lossy(&bytes)).map_err(|_| Status::Failed),
            Err(Failure::Skip(status)) => Err(status),
            Err(halt) => return Err(halt),
        };
        self.listings.insert(id, read.clone());
        read.map_err(Failure::Skip)
    }

    async fn search(&mut self, query: &str) -> Result<Vec<Card>, Failure> {
        let key = query.to_lowercase();
        if let Some(known) = self.searches.get(&key) {
            return Ok(known.clone());
        }
        let page = self.request(booth::search_url(query)).await?;
        let cards = booth::parse_search(&String::from_utf8_lossy(&page));
        self.searches.insert(key, cards.clone());
        Ok(cards)
    }

    async fn confirmed(&mut self, found: Listing) -> Result<LookupResult, Failure> {
        self.web.pause(self.pictures).await;
        let (cover, small) = fetch_covers(&self.web, &found.images).await.map_err(|_| Failure::Skip(Status::Failed))?;
        Ok(LookupResult::Confirmed { listing: Box::new(found), cover, small })
    }

    async fn compare_others(&mut self, lookup: &Lookup) -> Result<LookupResult, Failure> {
        let mut unread = false;
        for card in lookup.others.iter().skip(1) {
            match self.listing(card.id).await {
                Ok(found) if lookup.confirms(&found) => {
                    return self.confirmed(found).await.map_err(|failure| match failure {
                        Failure::Skip(_) => Failure::Keep,
                        other => other,
                    });
                }
                Ok(_) => {}
                Err(Failure::Skip(status)) => unread |= status == Status::Failed,
                Err(halt) => return Err(halt),
            }
        }
        if unread {
            return Err(Failure::Keep);
        }
        Ok(LookupResult::Compared(lookup.others.clone()))
    }

    async fn find(&mut self, lookup: &Lookup) -> Result<LookupResult, Failure> {
        if let Some(hint) = lookup.hint {
            match self.listing(hint).await {
                Ok(found) if lookup.confirms(&found) => return self.confirmed(found).await,
                Ok(found) if lookup.purchased => {
                    let item = found.item;
                    return Ok(LookupResult::Candidates(vec![Card { id: item.id, name: item.name, shop: item.shop }]));
                }
                Err(failure) if lookup.purchased => return Err(failure),
                Ok(_) | Err(Failure::Skip(Status::Gone | Status::NeedsLogin)) => {}
                Err(failure) => return Err(failure),
            }
        }
        let mut cards: Vec<Card> = Vec::new();
        for query in &lookup.queries {
            let mut found = lookup.same_shop_first(self.search(query).await?);
            found.truncate(CANDIDATES);
            let Some(first) = found.first() else {
                continue;
            };
            let first = self.listing(first.id).await?;
            if lookup.confirms(&first) {
                return self.confirmed(first).await;
            }
            cards = if cards.is_empty() { found } else { [&cards[..1], &found[..1], &cards[1..]].concat() };
        }
        let mut seen = HashSet::new();
        cards.retain(|card| seen.insert(card.id));
        cards.truncate(CANDIDATES);
        Ok(if cards.is_empty() { LookupResult::NotFound } else { LookupResult::Candidates(cards) })
    }
}

fn skipped(status: Status) -> LookupResult {
    match status {
        Status::NeedsLogin => LookupResult::NeedsLogin,
        Status::Gone => LookupResult::Gone,
        _ => LookupResult::Failed,
    }
}

pub async fn fetch_listing(web: &impl Web, product: u64) -> Result<Listing, String> {
    let page = web.get(booth::listing_url(product), false).await.map_err(|error| error.to_string())?;
    booth::parse_listing(&String::from_utf8_lossy(&page.bytes))
}

pub async fn fetch_picture(web: &impl Web, url: &str) -> Result<Option<Picture>, String> {
    let fetched = match web.get(url.to_owned(), false).await {
        Err(FetchError::Status { code: 403, .. }) => web.get(url.to_owned(), true).await,
        other => other,
    };
    match fetched {
        Ok(Fetched { bytes, mime }) => {
            let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".to_owned() };
            Ok(Some(Picture { bytes, mime }))
        }
        Err(FetchError::Status { .. }) => Ok(None),
        Err(FetchError::Network(error)) => Err(error),
    }
}

pub async fn fetch_covers(web: &impl Web, images: &[String]) -> Result<(Option<Picture>, Option<Picture>), String> {
    let Some((url, small_url)) = images.first().and_then(|url| Some((url, booth::small_image_url(url)?))) else {
        return Ok((None, None));
    };
    let cover = fetch_picture(web, url).await?;
    let small = if cover.is_some() { fetch_picture(web, &small_url).await? } else { None };
    Ok((cover, small))
}

#[cfg(test)]
mod tests;
