use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use snowcase_booth::{FetchError, Fetched};

use super::Web;

pub(crate) struct Site {
    pages: HashMap<String, Result<String, u16>>,
    pub(crate) asked: RefCell<Vec<String>>,
    pub(crate) waited: Cell<Duration>,
}

impl Site {
    pub(crate) fn new(pages: impl IntoIterator<Item = (String, Result<String, u16>)>) -> Self {
        Self { pages: pages.into_iter().collect(), asked: RefCell::default(), waited: Cell::default() }
    }
}

impl Web for &Site {
    async fn get(&self, url: String, _: bool) -> Result<Fetched, FetchError> {
        let page = self.pages.get(&url).cloned().unwrap_or(Err(404));
        self.asked.borrow_mut().push(url);
        let page = page.map_err(|code| FetchError::Status { code, retry_after: None })?;
        Ok(Fetched { bytes: page.into_bytes(), mime: "text/html".into() })
    }

    async fn pause(&self, wait: Duration) {
        self.waited.set(self.waited.get() + wait);
    }
}

pub(crate) fn finish<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(done) => done,
        Poll::Pending => panic!("the fake site answers at once"),
    }
}
