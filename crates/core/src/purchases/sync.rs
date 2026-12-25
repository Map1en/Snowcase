use std::time::Duration;

use snowcase_booth::{self as booth, FetchError, Purchase};

use crate::snapshot::Snapshot;
use crate::web::Web;

const LISTS: [&str; 3] = ["library", "library/gifts", "library/free_downloads"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    Expired,
    Refused,
    Unreadable(u16),
    Failed(String),
}

impl From<FetchError> for SyncError {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::Status { code: 300..=399 | 401, .. } => Self::Expired,
            FetchError::Status { code: 403 | 429, .. } => Self::Refused,
            FetchError::Status { code, .. } => Self::Unreadable(code),
            FetchError::Network(error) => Self::Failed(error),
        }
    }
}

pub struct AccountReader<W, P> {
    web: W,
    pace: Duration,
    read: usize,
    on_page: P,
}

impl<W: Web, P: FnMut(usize)> AccountReader<W, P> {
    pub fn new(web: W, pace: Duration, on_page: P) -> Self {
        Self { web, pace, read: 0, on_page }
    }

    async fn page(&mut self, url: String) -> Result<String, SyncError> {
        self.read += 1;
        (self.on_page)(self.read);
        self.web.pause(self.pace).await;
        let fetched = self.web.get(url, false).await?;
        Ok(String::from_utf8_lossy(&fetched.bytes).into_owned())
    }

    pub async fn purchases(&mut self) -> Result<Vec<Purchase>, SyncError> {
        let mut purchases: Vec<Purchase> = Vec::new();
        for list in LISTS {
            for page in 1.. {
                let url = format!("{}{list}?page={page}", booth::ACCOUNTS);
                let html = self.page(url.clone()).await?;
                let found = booth::parse_purchases(&html, &url);
                let last = found.is_empty() || !booth::has_page(&html, page + 1);
                purchases.extend(found);
                if last {
                    break;
                }
            }
        }
        Ok(purchases)
    }

    pub async fn new_orders(&mut self, library: &Snapshot) -> Result<Vec<u64>, SyncError> {
        let mut orders: Vec<u64> = Vec::new();
        for page in 1.. {
            let html = self.page(format!("{}orders?page={page}", booth::ACCOUNTS)).await?;
            let unread = library.unread_orders(&booth::parse_orders(&html));
            let last = unread.is_empty() || !booth::has_page(&html, page + 1);
            orders.extend(unread);
            if last {
                break;
            }
        }
        orders.sort_unstable();
        Ok(orders)
    }

    pub async fn order_products(&mut self, order: u64) -> Result<Option<Vec<u64>>, SyncError> {
        match self.page(booth::order_url(order)).await {
            Ok(html) => Ok(Some(booth::parse_order_products(&html))),
            Err(SyncError::Unreadable(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
