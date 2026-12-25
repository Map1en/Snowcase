use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use snowcase_booth::{FetchError, Fetched};
use snowcase_core::Web;

pub type Fetch = Arc<dyn Fn(&str, bool) -> Result<Fetched, FetchError> + Send + Sync>;

pub(super) struct Online {
    pub(super) fetch: Fetch,
    pub(super) executor: BackgroundExecutor,
}

impl Web for Online {
    async fn get(&self, url: String, referer: bool) -> Result<Fetched, FetchError> {
        let fetch = self.fetch.clone();
        self.executor.spawn(async move { fetch(&url, referer) }).await
    }

    async fn pause(&self, wait: Duration) {
        if !wait.is_zero() {
            self.executor.timer(wait).await;
        }
    }
}
