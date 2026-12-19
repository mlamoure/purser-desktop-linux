use purser_desktop::bench::stats;
use purser_desktop::data::{ApiTransaction, Cleared, date_words, synthetic_rows};
use std::time::Duration;

#[test]
fn a_row_is_spoken_as_payee_amount_date_cleared() {
    let row = ApiTransaction {
        id: "txn-1".into(),
        date: "2026-12-13".into(),
        payee: Some("Northwind Grocers".into()),
        description: None,
        amount: "-83.1200".into(),
        status: "expected".into(),
    }
    .into_row()
    .unwrap();
    assert_eq!(
        row.accessible_label(),
        "Northwind Grocers, minus $83.12, December 13, 2026, not cleared"
    );
    assert_eq!(row.date_short(), "Dec 13, 2026");
}

#[test]
fn statuses_map_to_cleared_states() {
    assert_eq!(Cleared::from_status("posted"), Cleared::Cleared);
    assert_eq!(Cleared::from_status("pending"), Cleared::Pending);
    assert_eq!(Cleared::from_status("expected"), Cleared::NotCleared);
}

#[test]
fn dates() {
    assert_eq!(
        date_words("2026-01-05", false).as_deref(),
        Some("January 5, 2026")
    );
    assert_eq!(date_words("2026-13-05", false), None);
    assert_eq!(date_words("bad", true), None);
}

#[test]
fn synthetic_rows_are_deterministic_and_complete() {
    let a = synthetic_rows(50_000);
    assert_eq!(a.len(), 50_000);
    assert_eq!(a, synthetic_rows(50_000));
}

#[test]
fn frame_stats() {
    let ms = |v: u64| Duration::from_millis(v);
    let s = stats(&[ms(16), ms(17), ms(17), ms(33)]);
    assert_eq!(s.frames, 4);
    assert_eq!(s.max_ms, 33.0);
    assert_eq!(s.over_25ms, 1);
    assert_eq!(stats(&[]).frames, 0);
}
