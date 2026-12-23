use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};

const USER_AGENT: &str = concat!("Snowcase/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(20);
const SMALL: &str = "c/300x300_a2_g5/";
const PXIMG: &str = "https://booth.pximg.net/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoothItem {
    pub id: u64,
    pub name: String,
    pub shop: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Card {
    pub id: u64,
    pub name: String,
    pub shop: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPage {
    pub id: u64,
    pub name: String,
    pub shop: String,
    pub url: String,
    pub category: Option<String>,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub variations: Vec<ListedVariation>,
    pub description: String,
    pub images: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedVariation {
    pub name: String,
    pub price: Option<u64>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub item: BoothItem,
    pub page: ListedPage,
    pub images: Vec<String>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Status { code: u16, retry_after: Option<u64> },
    Network(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status { code, .. } => write!(f, "HTTP {code}"),
            Self::Network(error) => f.write_str(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub bytes: Vec<u8>,
    pub mime: String,
}

#[derive(Deserialize)]
struct Page {
    id: u64,
    name: String,
    url: String,
    shop: Shop,
    #[serde(default)]
    images: Vec<PageImage>,
    #[serde(default)]
    variations: Vec<Variation>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    category: Option<Named>,
    #[serde(default)]
    tags: Option<Vec<Named>>,
    #[serde(default)]
    published_at: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Shop {
    name: String,
}

#[derive(Deserialize)]
struct PageImage {
    original: String,
}

#[derive(Deserialize)]
struct Variation {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    price: Option<serde_json::Value>,
    #[serde(default)]
    downloadables: Option<Vec<Downloadable>>,
}

#[derive(Deserialize)]
struct Downloadable {
    #[serde(default)]
    name: Option<String>,
}

pub fn item_id(text: &str) -> Option<u64> {
    let text = text.trim();
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return text.parse().ok();
    }
    let host = text.split("://").nth(1).unwrap_or(text).split('/').next()?;
    if host != "booth.pm" && !host.ends_with(".booth.pm") {
        return None;
    }
    let (_, rest) = text.split_once("/items/")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

pub fn shortcut_item_id(text: &str) -> Option<u64> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("URL="))
        .find_map(|url| item_id(url).filter(|_| url.contains("booth.pm")))
}

pub fn parse_listing(json: &str) -> Result<Listing, String> {
    let page: Page = serde_json::from_str(json).map_err(|error| error.to_string())?;
    let images: Vec<String> = page.images.into_iter().map(|image| image.original).collect();
    let variations: Vec<ListedVariation> = page
        .variations
        .into_iter()
        .map(|variation| ListedVariation {
            name: variation.name.unwrap_or_default(),
            price: variation.price.and_then(|price| price.as_u64()),
            files: variation.downloadables.unwrap_or_default().into_iter().filter_map(|file| file.name).collect(),
        })
        .collect();
    let files = variations.iter().flat_map(|variation| variation.files.iter().cloned()).collect();
    Ok(Listing {
        page: ListedPage {
            id: page.id,
            name: page.name.clone(),
            shop: page.shop.name.clone(),
            url: page.url.clone(),
            category: page.category.map(|category| category.name),
            published_at: page.published_at,
            tags: page.tags.into_iter().flatten().map(|tag| tag.name).collect(),
            variations,
            description: page.description.unwrap_or_default(),
            images: images.clone(),
        },
        item: BoothItem {
            id: page.id,
            name: page.name,
            shop: page.shop.name,
            url: page.url,
        },
        images,
        files,
    })
}

static CARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<li class="item-card[^"]*"([^>]*)>"#).unwrap());
static SHOP_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"item-card__shop-name">([^<]*)<"#).unwrap());
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"data-product-(id|name|brand)="([^"]*)""#).unwrap());

pub fn parse_search(html: &str) -> Vec<Card> {
    CARD.captures_iter(html)
        .filter(|card| !card[1].contains("no_result_suggest"))
        .filter_map(|card| {
            let (mut id, mut name, mut shop) = (None, String::new(), String::new());
            for attribute in ATTRIBUTE.captures_iter(&card[1]) {
                let value = unescape(&attribute[2]);
                match &attribute[1] {
                    "id" => id = value.parse().ok(),
                    "name" => name = value,
                    _ => shop = value,
                }
            }
            let rest = &html[card.get(0)?.end()..];
            let rest = rest.split("<li class=\"item-card").next()?;
            if let Some(shown) = SHOP_NAME.captures(rest) {
                shop = unescape(&shown[1]);
            }
            Some(Card { id: id?, name, shop })
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Purchase {
    pub id: u64,
    pub name: String,
    pub shop: String,
    pub link: String,
    pub files: Vec<String>,
}

static ITEM_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"/items/(\d+)""#).unwrap());
static PRODUCT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"font-bold[^"]*">([^<]*)<"#).unwrap());
static PRODUCT_SHOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<img alt="([^"]*)""#).unwrap());
static ORDER_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="/orders/(\d+)""#).unwrap());
static ORDER_PRODUCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"class="nav" href="https://[^"/]+/(?:[a-z-]+/)?items/(\d+)""#).unwrap());
static FILE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<div class="text-14">([^<]*)</div>"#).unwrap());

pub fn parse_purchases(html: &str, link: &str) -> Vec<Purchase> {
    html.split("l-library-item-thumbnail")
        .skip(1)
        .filter_map(|product| {
            let id = ITEM_LINK.captures(product)?[1].parse().ok()?;
            let files = FILE_NAME.captures_iter(product).map(|file| unescape(file[1].trim())).collect();
            let text = |pattern: &Regex| pattern.captures(product).map(|found| unescape(found[1].trim())).unwrap_or_default();
            Some(Purchase { id, name: text(&PRODUCT_NAME), shop: text(&PRODUCT_SHOP), link: link.to_owned(), files })
        })
        .collect()
}

fn numbers(pattern: &Regex, html: &str) -> Vec<u64> {
    let mut found: Vec<u64> = pattern.captures_iter(html).filter_map(|number| number[1].parse().ok()).collect();
    found.sort_unstable();
    found.dedup();
    found
}

pub fn parse_orders(html: &str) -> Vec<u64> {
    numbers(&ORDER_LINK, html)
}

pub fn parse_order_products(html: &str) -> Vec<u64> {
    numbers(&ORDER_PRODUCT, html)
}

pub fn order_url(order: u64) -> String {
    format!("{ACCOUNTS}orders/{order}")
}

pub fn has_page(html: &str, page: usize) -> bool {
    html.contains(&format!("page={page}\""))
}

fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub fn search_url(query: &str) -> String {
    let mut encoded = String::new();
    for byte in query.trim().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("https://booth.pm/ja/search/{encoded}")
}

pub fn listing_url(id: u64) -> String {
    format!("https://api.booth.pm/vroid/items/{id}")
}

pub fn small_image_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix(PXIMG)?;
    Some(format!("{PXIMG}{SMALL}{rest}"))
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into()
});

pub const ACCOUNTS: &str = "https://accounts.booth.pm/";

pub fn get_signed_in(url: &str, session: &str) -> Result<Fetched, FetchError> {
    if !url.starts_with(ACCOUNTS) {
        return Err(FetchError::Network("the session is only for the account pages".to_owned()));
    }
    let request = AGENT.get(url).config().max_redirects(0).build();
    read(request.header("User-Agent", USER_AGENT).header("Cookie", session).call())
}

pub fn get(url: &str, referer: bool) -> Result<Fetched, FetchError> {
    let mut request = AGENT.get(url).header("User-Agent", USER_AGENT);
    if referer {
        request = request.header("Referer", "https://booth.pm/");
    }
    read(request.call())
}

fn read(reply: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Fetched, FetchError> {
    let mut response = reply.map_err(|error| FetchError::Network(error.to_string()))?;
    let code = response.status().as_u16();
    if code != 200 {
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        return Err(FetchError::Status { code, retry_after });
    }
    let mime = response.body().mime_type().unwrap_or_default().trim().to_owned();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|error| FetchError::Network(error.to_string()))?;
    Ok(Fetched { bytes, mime })
}

#[cfg(test)]
mod tests;
