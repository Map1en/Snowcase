use std::cell::RefCell;

use super::*;
use crate::library::Library;
use crate::web::fake::{Site, finish};

fn account<const N: usize>(pages: [(&str, Result<&str, u16>); N]) -> Site {
    Site::new(pages.map(|(path, page)| (format!("{}{path}", booth::ACCOUNTS), page.map(str::to_owned))))
}

fn asked(site: &Site) -> Vec<String> {
    site.asked.borrow().iter().map(|url| url.trim_start_matches(booth::ACCOUNTS).to_owned()).collect()
}

const FIRST: &str = r#"<img class="l-library-item-thumbnail" /><a href="https://booth.pm/ja/items/1"></a><a href="?page=2">"#;
const SECOND: &str = r#"<img class="l-library-item-thumbnail" /><a href="https://booth.pm/ja/items/2"></a>"#;

#[test]
fn every_list_is_read_to_its_last_page() {
    let site = account([("library?page=1", Ok(FIRST)), ("library?page=2", Ok(SECOND)), ("library/gifts?page=1", Ok(SECOND)), ("library/free_downloads?page=1", Ok(""))]);
    let pages = RefCell::new(Vec::new());
    let mut reader = AccountReader::new(&site, Duration::ZERO, |page| pages.borrow_mut().push(page));

    let purchases = finish(reader.purchases()).unwrap();

    assert_eq!(purchases.iter().map(|purchase| purchase.id).collect::<Vec<_>>(), [1, 2, 2]);
    assert_eq!(asked(&site), ["library?page=1", "library?page=2", "library/gifts?page=1", "library/free_downloads?page=1"]);
    assert_eq!(*pages.borrow(), [1, 2, 3, 4]);
}

#[test]
fn orders_are_read_until_a_page_has_nothing_new() {
    let data = tempfile::tempdir().unwrap();
    let mut library = Library::open(data.path()).unwrap();
    library.save_order(30, &[1]).unwrap();
    library.reload_purchases().unwrap();
    let site = account([
        ("orders?page=1", Ok(r#"<a href="/orders/50"><a href="/orders/40"><a href="?page=2">"#)),
        ("orders?page=2", Ok(r#"<a href="/orders/30"><a href="?page=3">"#)),
        ("orders/40", Err(500)),
        ("orders/50", Ok(r#"<a class="nav" href="https://shop.booth.pm/items/9">"#)),
    ]);
    let mut reader = AccountReader::new(&site, Duration::ZERO, |_| {});

    assert_eq!(finish(reader.new_orders(&library)).unwrap(), [40, 50], "oldest first");
    assert_eq!(asked(&site), ["orders?page=1", "orders?page=2"]);
    assert_eq!(finish(reader.order_products(40)), Ok(None), "one unreadable order does not stop the rest");
    assert_eq!(finish(reader.order_products(50)), Ok(Some(vec![9])));
}

#[test]
fn a_redirect_means_the_session_expired_and_a_refusal_is_told_apart() {
    for (code, error) in [
        (302, SyncError::Expired),
        (401, SyncError::Expired),
        (403, SyncError::Refused),
        (429, SyncError::Refused),
        (500, SyncError::Unreadable(500)),
    ] {
        let site = account([("library?page=1", Err(code))]);
        let mut reader = AccountReader::new(&site, Duration::ZERO, |_| {});
        assert_eq!(finish(reader.purchases()), Err(error), "{code}");
    }
}
