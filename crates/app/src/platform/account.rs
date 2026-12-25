use std::sync::Arc;

use snowcase_booth::{FetchError, Fetched};

pub trait Account: Send + Sync {
    fn is_signed_in(&self) -> bool;
    fn sign_in(&self) -> Result<bool, String>;
    fn read(&self, url: &str) -> Result<Fetched, FetchError>;
    fn sign_out(&self);
}

#[cfg(windows)]
pub fn stored_account() -> Option<Arc<dyn Account>> {
    Some(Arc::new(super::booth_login::Stored))
}

#[cfg(not(windows))]
pub fn stored_account() -> Option<Arc<dyn Account>> {
    None
}
