use super::*;

#[test]
fn a_search_term_drops_versions_dates_and_separators_and_splits_camel_case() {
    for (title, query) in [
        ("MarbleEvening", Some("Marble Evening")),
        ("Hotaru-まふゆ_シアン", Some("Hotaru まふゆ シアン")),
        ("Lemon_Striped_Blouse_v1.0.2.unitypackage", Some("Lemon Striped Blouse")),
        ("plain_blouse_ver1.001_20250102", Some("plain blouse")),
        ("1", None),
        ("2024", None),
        ("ab", None),
    ] {
        assert_eq!(query_of(title).as_deref(), query, "{title}");
    }
}

#[test]
fn a_download_matches_a_local_file_whatever_its_version_or_separators() {
    assert!(same_download("Seashell_v1.0.0.zip", "Seashell_v1.0.1.zip"));
    assert!(same_download("D:/assets/Hair/Kikyo-1.2.0.zip", "Kikyo_1.0.2.zip"));
    assert!(same_download("ＭｏｏｎＬｉｇｈｔ.unitypackage", "moonlight.zip"));
    assert!(!same_download("Hair.zip", "Hair_PSD.zip"));
    assert!(!same_download("v1.zip", "v1.zip"));
    assert!(!same_download("利用規約.pdf", "利用規約.pdf"), "only packages and archives identify an item");
}

#[test]
fn successes_speed_up_to_the_floor_and_busy_replies_back_off_then_stop() {
    let mut throttle = Throttle::new(Duration::from_millis(2000), Duration::from_millis(1500));
    for _ in 0..200 {
        assert_eq!(throttle.record(Ok(())), Next::Continue);
    }
    assert_eq!(throttle.interval, Duration::from_millis(1500));

    let busy = FetchError::Status { code: 429, retry_after: None };
    assert_eq!(throttle.record(Err(&busy)), Next::Retry(Duration::from_secs(30)));
    assert_eq!(throttle.interval, Duration::from_millis(3000));
    assert_eq!(
        throttle.record(Err(&FetchError::Status { code: 429, retry_after: Some(90) })),
        Next::Retry(Duration::from_secs(90))
    );
    assert_eq!(throttle.record(Err(&busy)), Next::Halt(Halt::Busy, DAY));
}

#[test]
fn one_forbidden_item_is_skipped_but_two_in_a_row_stop_for_a_day() {
    let mut throttle = Throttle::new(Duration::from_secs(2), Duration::from_millis(1500));
    let forbidden = FetchError::Status { code: 403, retry_after: None };
    assert_eq!(throttle.record(Err(&forbidden)), Next::Skip(Status::NeedsLogin));
    assert_eq!(throttle.record(Ok(())), Next::Continue);
    assert_eq!(throttle.record(Err(&forbidden)), Next::Skip(Status::NeedsLogin));
    assert_eq!(throttle.record(Err(&forbidden)), Next::Halt(Halt::Refused, DAY));
    assert_eq!(throttle.record(Err(&FetchError::Status { code: 404, retry_after: None })), Next::Skip(Status::Gone));
}

#[test]
fn one_unreachable_item_is_skipped_but_the_next_one_in_a_row_stops_the_lookup() {
    let mut throttle = Throttle::new(Duration::from_secs(2), Duration::from_millis(1500));
    let unreachable = FetchError::Network("offline".into());
    let retry = Next::Retry(Duration::from_secs(10));
    for _ in 0..2 {
        assert_eq!(throttle.record(Err(&unreachable)), retry);
        assert_eq!(throttle.record(Err(&unreachable)), retry);
        assert_eq!(throttle.record(Err(&unreachable)), Next::Skip(Status::Failed));
        assert_eq!(throttle.record(Ok(())), Next::Continue);
    }
    let down = FetchError::Status { code: 503, retry_after: None };
    for reply in [&down, &unreachable, &down] {
        throttle.record(Err(reply));
    }
    assert_eq!(throttle.record(Err(&unreachable)), Next::Halt(Halt::Offline, Duration::from_secs(60)));
}

#[test]
fn waits_jitter_around_the_interval() {
    let mut throttle = Throttle::new(Duration::from_secs(2), Duration::from_millis(1500));
    let waits: Vec<Duration> = (0..10).map(|_| throttle.wait()).collect();
    assert!(waits.iter().all(|wait| (Duration::from_millis(1500)..=Duration::from_millis(2500)).contains(wait)));
    assert!(waits.iter().any(|wait| *wait != waits[0]));
}

#[test]
fn purchases_go_first_then_what_was_asked_for_and_second_rounds_wait_unless_asked_for() {
    let lookup = |id: i64, purchased: bool, others: &[u64]| Lookup {
        item_id: ItemId(id),
        title: String::new(),
        queries: Vec::new(),
        shop: None,
        hint: None,
        purchased,
        files: Vec::new(),
        others: others.iter().map(|id| Card { id: *id, name: String::new(), shop: String::new() }).collect(),
    };
    let order = |asked: &[i64], shown: &[i64]| {
        let ids = |ids: &[i64]| ids.iter().copied().map(ItemId).collect::<Vec<_>>();
        let mut pending =
            vec![lookup(1, false, &[7, 8]), lookup(2, false, &[]), lookup(3, false, &[]), lookup(4, true, &[7, 8]), lookup(5, true, &[])];
        std::iter::from_fn(|| take_next(&mut pending, &ids(asked), &ids(shown))).map(|lookup| lookup.item_id.0).collect::<Vec<_>>()
    };
    assert_eq!(order(&[], &[]), [5, 2, 3, 4, 1], "second rounds come last, each round starts with purchases");
    assert_eq!(order(&[], &[1, 3]), [5, 3, 2, 4, 1], "what is on screen goes before the rest of its round");
    assert_eq!(order(&[1], &[3]), [5, 1, 3, 2, 4], "an item asked for does not wait for the second round");
    assert_eq!(order(&[2, 4], &[4, 3]), [4, 5, 2, 3, 1], "asked for goes before shown");
}
