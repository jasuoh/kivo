use kivo_model::build_outdated;

const DAY: u64 = 86_400;
/// 2026-12-23.
const BUILT: u64 = 1_798_000_000;

#[test]
fn a_build_is_outdated_only_after_more_than_60_days() {
    assert!(!build_outdated(BUILT, BUILT));
    assert!(!build_outdated(BUILT, BUILT + 59 * DAY));
    assert!(!build_outdated(BUILT, BUILT + 60 * DAY));
    assert!(build_outdated(BUILT, BUILT + 60 * DAY + 1));
    assert!(build_outdated(BUILT, BUILT + 400 * DAY));
}

#[test]
fn a_clock_before_the_build_is_no_reason_for_the_notice() {
    assert!(!build_outdated(BUILT, 0));
    assert!(!build_outdated(BUILT, BUILT - 1));
}
