use std::future::Future;
use std::time::Duration;

use snowcase_booth::{FetchError, Fetched};

pub trait Web {
    fn get(&self, url: String, referer: bool) -> impl Future<Output = Result<Fetched, FetchError>>;
    fn pause(&self, wait: Duration) -> impl Future<Output = ()>;
}

#[cfg(test)]
pub(crate) mod fake;
