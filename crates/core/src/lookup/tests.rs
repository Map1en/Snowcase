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
    assert_eq!(throttle.record(Err(&busy)), Next::StopToday);
}

#[test]
fn one_forbidden_item_is_skipped_but_two_in_a_row_stop_for_a_day() {
    let mut throttle = Throttle::new(Duration::from_secs(2), Duration::from_millis(1500));
    let forbidden = FetchError::Status { code: 403, retry_after: None };
    assert_eq!(throttle.record(Err(&forbidden)), Next::Skip(Status::NeedsLogin));
    assert_eq!(throttle.record(Ok(())), Next::Continue);
    assert_eq!(throttle.record(Err(&forbidden)), Next::Skip(Status::NeedsLogin));
    assert_eq!(throttle.record(Err(&forbidden)), Next::StopFor(Duration::from_secs(24 * 60 * 60)));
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
    assert_eq!(throttle.record(Err(&unreachable)), Next::Offline(Duration::from_secs(60)));
}

#[test]
fn waits_jitter_around_the_interval() {
    let mut throttle = Throttle::new(Duration::from_secs(2), Duration::from_millis(1500));
    let waits: Vec<Duration> = (0..10).map(|_| throttle.wait()).collect();
    assert!(waits.iter().all(|wait| (Duration::from_millis(1500)..=Duration::from_millis(2500)).contains(wait)));
    assert!(waits.iter().any(|wait| *wait != waits[0]));
}
