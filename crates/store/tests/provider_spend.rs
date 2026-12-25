use boblm_store::Store;

#[test]
fn a_first_failure_stores_no_figure_and_a_success_clears_the_error() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path().join("spend.sqlite")).unwrap();
    assert_eq!(
        store.reader().unwrap().provider_spend("codex-api").unwrap(),
        None
    );

    store
        .record_provider_spend_failure("codex-api", 100, 5, "OpenAI refused it.")
        .unwrap();
    let failed = store
        .reader()
        .unwrap()
        .provider_spend("codex-api")
        .unwrap()
        .unwrap();
    assert_eq!(failed.spend_usd, None);
    assert_eq!(failed.scope, None);
    assert_eq!(failed.checked_at, 5);
    assert_eq!(failed.error.as_deref(), Some("OpenAI refused it."));
    assert_eq!(failed.error_cycle_start, Some(100));

    store
        .record_provider_spend("codex-api", 100, 4.5, "key", 10)
        .unwrap();
    let ok = store
        .reader()
        .unwrap()
        .provider_spend("codex-api")
        .unwrap()
        .unwrap();
    assert_eq!(ok.spend_usd, Some(4.5));
    assert_eq!(ok.scope.as_deref(), Some("key"));
    assert_eq!(
        (ok.reported_at, ok.checked_at, ok.error),
        (Some(10), 10, None)
    );

    // A later failure keeps the figure and the cycle it belongs to.
    store
        .record_provider_spend_failure("codex-api", 200, 20, "Timed out.")
        .unwrap();
    let kept = store
        .reader()
        .unwrap()
        .provider_spend("codex-api")
        .unwrap()
        .unwrap();
    assert_eq!(
        (kept.cycle_start, kept.spend_usd, kept.reported_at),
        (100, Some(4.5), Some(10))
    );
    assert_eq!(
        (kept.checked_at, kept.error.as_deref()),
        (20, Some("Timed out."))
    );
}
