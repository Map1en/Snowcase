use snowcase_store::ItemId;

use super::*;
use crate::web::fake::{Site, finish};

type Page = (String, Result<String, u16>);

fn session(site: &Site) -> Session<&Site> {
    Session::new(site, Duration::ZERO, Duration::ZERO, Duration::ZERO)
}

fn product(id: u64, file: &str) -> Page {
    let page = format!(
        r#"{{"id":{id},"name":"Item {id}","url":"https://booth.pm/items/{id}","shop":{{"name":"Shop"}},"variations":[{{"downloadables":[{{"name":"{file}"}}]}}]}}"#
    );
    (booth::listing_url(id), Ok(page))
}

fn results(query: &str, ids: &[u64]) -> Page {
    let cards = ids.iter().map(|id| format!(r#"<li class="item-card" data-product-id="{id}" data-product-name="Item {id}">"#));
    (booth::search_url(query), Ok(cards.collect()))
}

fn hair() -> Lookup {
    Lookup {
        item_id: ItemId(1),
        title: "Hair".into(),
        queries: vec!["Hair".into()],
        shop: None,
        hint: None,
        purchased: false,
        files: vec!["Hair_v1.0.zip".into()],
        others: Vec::new(),
    }
}

fn ids(looked: &Looked) -> Vec<u64> {
    match &looked.result {
        Some(LookupResult::Candidates(cards) | LookupResult::Compared(cards)) => cards.iter().map(|card| card.id).collect(),
        Some(LookupResult::Confirmed { listing, .. }) => vec![listing.item.id],
        _ => Vec::new(),
    }
}

#[test]
fn only_the_first_search_result_is_opened_and_the_rest_wait_for_the_second_round() {
    let site = Site::new([results("Hair", &[1, 2, 3, 4]), product(1, "Hat.zip"), product(2, "Shoes.zip"), product(3, "Hair_v2.0.zip")]);
    let mut session = session(&site);

    let first = finish(session.look_up(&hair()));
    assert_eq!(ids(&first), [1, 2, 3], "at most three are kept");
    assert_eq!(first.result.as_ref().unwrap().status(), Status::Candidates);
    assert_eq!(*site.asked.borrow(), [booth::search_url("Hair"), booth::listing_url(1)]);

    let again = first.second_round(&hair()).unwrap();
    let second = finish(session.look_up(&again));
    assert_eq!(second.result.as_ref().unwrap().status(), Status::Confirmed);
    assert_eq!(ids(&second), [3]);
    assert!(second.second_round(&again).is_none());
}

#[test]
fn a_hint_is_tried_before_searching_and_a_purchase_is_offered_even_when_its_files_differ() {
    let site = Site::new([product(7, "Hair_v1.1.zip"), product(8, "Other.zip"), results("Hair", &[])]);
    let hinted = Lookup { hint: Some(7), ..hair() };
    assert_eq!(ids(&finish(session(&site).look_up(&hinted))), [7]);
    assert_eq!(*site.asked.borrow(), [booth::listing_url(7)]);

    let wrong = Lookup { hint: Some(8), ..hair() };
    assert_eq!(finish(session(&site).look_up(&wrong)).result, Some(LookupResult::NotFound));

    let bought = Lookup { purchased: true, ..wrong };
    let looked = finish(session(&site).look_up(&bought));
    assert_eq!((looked.result.as_ref().unwrap().status(), ids(&looked)), (Status::Candidates, vec![8]));
    assert!(looked.second_round(&bought).is_none(), "one candidate has nothing to compare");
}

#[test]
fn a_second_round_that_could_not_read_a_page_is_kept_for_later() {
    let cards = [1, 2, 3].map(|id| Card { id, name: String::new(), shop: String::new() }).to_vec();
    let again = Lookup { others: cards, ..hair() };
    let site = Site::new([(booth::listing_url(2), Err(410)), product(3, "Hat.zip")]);
    let looked = finish(session(&site).look_up(&again));
    assert_eq!(looked, Looked { result: None, halt: None });
    assert!(looked.has_failed());

    let site = Site::new([product(3, "Hat.zip")]);
    let looked = finish(session(&site).look_up(&again));
    assert_eq!(looked.result.unwrap().status(), Status::Compared, "a page that is gone is an answer");
}

#[test]
fn two_refusals_in_a_row_stop_for_a_day_but_one_only_skips_the_item() {
    let site = Site::new([(booth::search_url("Hair"), Err(403)), (booth::listing_url(5), Err(403))]);
    let mut session = session(&site);

    let skipped = finish(session.look_up(&hair()));
    assert_eq!((skipped.result.as_ref(), skipped.halt), (Some(&LookupResult::NeedsLogin), None));
    assert!(!skipped.has_failed());

    let day = Duration::from_secs(24 * 60 * 60);
    assert_eq!(finish(session.read_page(5)), PageRead::Halted(Halt::Refused, day));
}

#[test]
fn a_busy_site_is_asked_again_after_a_pause_and_a_page_is_read_once() {
    let site = Site::new([(booth::listing_url(5), Err(500)), (booth::listing_url(6), Err(404)), product(7, "Hat.zip")]);
    let mut session = session(&site);

    assert_eq!(finish(session.read_page(5)), PageRead::Unread);
    assert_eq!((site.asked.borrow().len(), site.waited.get()), (3, Duration::from_secs(20)));
    assert_eq!(finish(session.read_page(6)), PageRead::Gone);
    assert!(matches!(finish(session.read_page(7)), PageRead::Listed(_)));
    assert!(matches!(finish(session.read_page(7)), PageRead::Listed(_)));
    assert_eq!(site.asked.borrow().len(), 5);
}
