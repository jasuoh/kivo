//! When the chrome tells the user that the running build is old (#29). Local only: it compares the
//! release date of the Chromium in the binary with the clock.

/// Chromium stops enforcing its built-in certificate data 70 days after its own build
/// (docs/privacy.md, "Security trade-offs"); the notice comes before that.
const MAX_BUILD_AGE_SECS: u64 = 60 * 86_400;

/// Whether a Chromium released at `built` is older than 60 days at `now` (both Unix seconds).
/// A clock set before the release says nothing about its age.
pub fn build_outdated(built: u64, now: u64) -> bool {
    now.saturating_sub(built) > MAX_BUILD_AGE_SECS
}
