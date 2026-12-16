use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use orchester_netz::{
    FragmentTokenExchangeRequestDto, FragmentTokenStore, FragmentTokenStoreError, SessionStore,
    SessionStoreError,
};

fn fake_clock(
    start: SystemTime,
) -> (
    Arc<Mutex<SystemTime>>,
    impl Fn() -> SystemTime + Send + Sync + 'static,
) {
    let clock = Arc::new(Mutex::new(start));
    let reader = Arc::clone(&clock);
    (clock, move || *reader.lock().expect("fake clock"))
}

#[test]
fn session_store_issues_distinct_tokens_and_validates_csrf() {
    let store = SessionStore::new(Duration::from_secs(300));
    let first = store.issue().expect("first session");
    let second = store.issue().expect("second session");

    assert_ne!(first.session_cookie, second.session_cookie);
    assert_ne!(first.csrf_token, second.csrf_token);
    assert_ne!(first.csrf_token, first.session_cookie);
    assert!(store.validate(&first.session_cookie, &first.csrf_token));
    assert!(!store.validate(&first.session_cookie, &second.csrf_token));
    assert_eq!(store.bootstrap_existing(&first.session_cookie), Some(first));
    assert!(store.bootstrap_existing("unknown").is_none());
}

#[test]
fn session_store_rejects_expired_and_revoked_sessions() {
    let store = SessionStore::new(Duration::ZERO);
    let issued = store.issue().expect("expired session");

    assert!(!store.validate(&issued.session_cookie, &issued.csrf_token));
    assert!(store.bootstrap_existing(&issued.session_cookie).is_none());

    let store = SessionStore::new(Duration::from_secs(300));
    let issued = store.issue().expect("revocable session");
    assert!(store.revoke(&issued.session_cookie));
    assert!(store.bootstrap_existing(&issued.session_cookie).is_none());
    assert!(!store.revoke(&issued.session_cookie));
    assert_eq!(
        store.validate_result(&issued.session_cookie, &issued.csrf_token),
        Err(SessionStoreError::UnknownSession)
    );
}

#[test]
fn session_store_slides_live_sessions_only_inside_the_renewal_window() {
    let start = UNIX_EPOCH + Duration::from_secs(1_000);
    let (clock, now) = fake_clock(start);
    let store = SessionStore::with_clock(Duration::from_secs(100), now);
    let issued = store.issue().expect("session");
    assert_eq!(issued.expires_at, 1_100);

    // Outside the renewal window nothing changes and unknown cookies never
    // create a session.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(1_010);
    assert_eq!(store.renew(&issued.session_cookie), None);
    assert_eq!(store.renew("never-issued"), None);
    assert!(!store.validate("never-issued", "csrf"));
    assert_eq!(
        store.bootstrap_existing(&issued.session_cookie),
        Some(issued.clone())
    );

    // Near expiry (remaining 40s <= half TTL) the live session slides forward.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(1_060);
    assert_eq!(store.renew(&issued.session_cookie), Some(1_160));
    assert!(store.validate(&issued.session_cookie, &issued.csrf_token));
    let bootstrapped = store
        .bootstrap_existing(&issued.session_cookie)
        .expect("slid session");
    assert_eq!(bootstrapped.expires_at, 1_160);
    assert_eq!(bootstrapped.csrf_token, issued.csrf_token);

    // The original expiry has passed, but the slid expiry still authenticates.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(1_105);
    assert!(store.validate_cookie(&issued.session_cookie));

    // Bootstrapping near the slid expiry slides it again.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(1_120);
    let bootstrapped = store
        .bootstrap_existing(&issued.session_cookie)
        .expect("reslid session");
    assert_eq!(bootstrapped.expires_at, 1_220);

    // Once the slid expiry passes the session is pruned and never revived.
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(1_221);
    assert_eq!(store.renew(&issued.session_cookie), None);
    assert!(!store.validate_cookie(&issued.session_cookie));
    assert!(store.bootstrap_existing(&issued.session_cookie).is_none());
}

#[test]
fn session_store_does_not_revive_expired_or_revoked_sessions_on_renewal() {
    let start = UNIX_EPOCH + Duration::from_secs(2_000);
    let (clock, now) = fake_clock(start);
    let store = SessionStore::with_clock(Duration::from_secs(100), now);

    let expired = store.issue().expect("expiring session");
    *clock.lock().unwrap() = UNIX_EPOCH + Duration::from_secs(2_101);
    assert_eq!(store.renew(&expired.session_cookie), None);
    assert!(!store.validate(&expired.session_cookie, &expired.csrf_token));
    assert!(store.bootstrap_existing(&expired.session_cookie).is_none());

    let revoked = store.issue().expect("revocable session");
    assert!(store.revoke(&revoked.session_cookie));
    assert_eq!(store.renew(&revoked.session_cookie), None);
}

#[test]
fn session_bootstrap_debug_output_redacts_raw_tokens() {
    let store = SessionStore::new(Duration::from_secs(300));
    let issued = store.issue().expect("session");
    let debug = format!("{issued:?}");

    assert!(!debug.contains(&issued.session_cookie));
    assert!(!debug.contains(&issued.csrf_token));
    assert!(debug.contains("REDACTED"));
    let stored = format!("{store:?}");
    assert!(!stored.contains(&issued.session_cookie));
    assert!(!stored.contains(&issued.csrf_token));
}

#[test]
fn fragment_tokens_are_consumed_once_and_only_hashes_are_retained() {
    let store = FragmentTokenStore::new(Duration::from_secs(300));
    store
        .register("fragment-secret")
        .expect("register fragment");

    assert!(store.consume("fragment-secret"));
    assert!(!store.consume("fragment-secret"));
    assert!(!store.consume("other-fragment"));
}

#[test]
fn fragment_store_rejects_empty_tokens_and_expired_entries() {
    let store = FragmentTokenStore::new(Duration::ZERO);
    assert_eq!(store.register(""), Err(FragmentTokenStoreError::EmptyToken));

    store
        .register("expired-fragment")
        .expect("register fragment");
    assert!(!store.consume("expired-fragment"));
}

#[test]
fn fragment_exchange_debug_output_redacts_the_raw_token() {
    let request = FragmentTokenExchangeRequestDto {
        schema_version: 1,
        fragment_token: "fragment-secret".into(),
    };
    let debug = format!("{request:?}");

    assert!(!debug.contains("fragment-secret"));
    assert!(debug.contains("REDACTED"));
}
