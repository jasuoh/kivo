//! Behaviour of `Shield` against the committed sample list (`data/sample/filters/`).
//! These tests never touch the network.

use browser_shield::{Decision, Shield};

fn sample_shield() -> Shield {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/sample/filters/sample.txt"
    );
    let list = std::fs::read_to_string(path).expect("sample list is committed");
    Shield::from_lists(&[list])
}

const PAGE: &str = "https://www.example.org/article";

#[test]
fn third_party_ad_url_is_blocked() {
    let shield = sample_shield();
    let decision = shield.check("https://ads.example-adnet.test/serve.js", PAGE, "script");
    assert_eq!(decision, Decision::Block);
}

#[test]
fn third_party_only_rule_does_not_block_first_party_use() {
    let shield = sample_shield();
    let decision = shield.check(
        "https://ads.example-adnet.test/serve.js",
        "https://www.example-adnet.test/",
        "script",
    );
    assert_eq!(decision, Decision::Allow);
}

#[test]
fn first_party_normal_url_is_allowed() {
    let shield = sample_shield();
    let decision = shield.check("https://www.example.org/static/app.js", PAGE, "script");
    assert_eq!(decision, Decision::Allow);
}

#[test]
fn exception_rule_wins_over_block_rule() {
    let shield = sample_shield();
    assert_eq!(
        shield.check(
            "https://tracker.example-metrics.test/pixel.gif",
            PAGE,
            "image"
        ),
        Decision::Block
    );
    assert_eq!(
        shield.check(
            "https://tracker.example-metrics.test/consent.js",
            PAGE,
            "script"
        ),
        Decision::Allow
    );
}

#[test]
fn removeparam_rule_redirects_to_clean_url() {
    let shield = sample_shield();
    let decision = shield.check(
        "https://news.example.org/story?id=7&utm_source=feed",
        "https://news.example.org/",
        "document",
    );
    assert_eq!(
        decision,
        Decision::Redirect("https://news.example.org/story?id=7".to_string())
    );
}

#[test]
fn cosmetic_css_contains_generic_and_site_rules() {
    let shield = sample_shield();
    let css = shield.cosmetic_css("https://www.example.org/");
    assert!(css.contains(r#"div[id^="sponsored-"]"#), "css: {css}");
    assert!(css.contains(".promo-box"), "css: {css}");
    assert!(css.contains("display: none !important"), "css: {css}");
}

#[test]
fn cosmetic_exception_removes_generic_rule_for_that_site() {
    let shield = sample_shield();
    let css = shield.cosmetic_css("https://quiet.example.org/");
    assert!(!css.contains("sponsored-"), "css: {css}");
}

#[test]
fn cosmetic_css_is_empty_for_unparseable_url() {
    let shield = sample_shield();
    assert_eq!(shield.cosmetic_css("not a url"), "");
}

#[test]
fn disabled_shield_allows_everything_and_hides_nothing() {
    let mut shield = sample_shield();
    assert!(shield.enabled());
    shield.set_enabled(false);
    assert!(!shield.enabled());
    assert_eq!(
        shield.check("https://ads.example-adnet.test/serve.js", PAGE, "script"),
        Decision::Allow
    );
    assert_eq!(shield.cosmetic_css("https://www.example.org/"), "");
}

#[test]
fn serialize_then_deserialize_gives_same_decisions() {
    let original = sample_shield();
    let bytes = original.serialize();
    let restored = Shield::deserialize_trusted_cache(&bytes).expect("round trip");

    let cases = [
        ("https://ads.example-adnet.test/serve.js", "script"),
        ("https://www.example.org/static/app.js", "script"),
        ("https://tracker.example-metrics.test/pixel.gif", "image"),
        ("https://tracker.example-metrics.test/consent.js", "script"),
        ("https://cdn.example.net/banner-ad/top.png", "image"),
        ("https://news.example.org/story?utm_source=feed", "document"),
    ];
    for (url, kind) in cases {
        assert_eq!(
            original.check(url, PAGE, kind),
            restored.check(url, PAGE, kind),
            "{url}"
        );
    }
    assert_eq!(
        original.cosmetic_css("https://www.example.org/"),
        restored.cosmetic_css("https://www.example.org/")
    );
}

#[test]
fn deserialize_rejects_garbage() {
    assert!(Shield::deserialize_trusted_cache(b"not an engine").is_err());
}

#[test]
fn shield_can_be_shared_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Shield>();
}

#[test]
fn preprocessor_keeps_only_rules_for_chromium() {
    let shield = sample_shield();
    let check = |host: &str| shield.check(&format!("https://{host}/x.js"), PAGE, "script");
    assert_eq!(check("firefox-only.example-adnet.test"), Decision::Allow);
    assert_eq!(check("not-firefox.example-adnet.test"), Decision::Block);
    assert_eq!(check("not-chromium.example-adnet.test"), Decision::Allow);
}

#[test]
fn procedural_or_invalid_selectors_do_not_reach_the_css() {
    let shield = sample_shield();
    let css = shield.cosmetic_css("https://www.example.org/");
    assert!(css.contains(".promo-box"), "css: {css}");
    assert!(!css.contains(":has-text"), "css: {css}");
    assert!(!css.contains("body"), "css: {css}");
    // Every `{` opens exactly one rule we wrote ourselves.
    let rules = css.lines().filter(|line| !line.is_empty()).count();
    assert_eq!(css.matches('{').count(), rules, "css: {css}");
    assert_eq!(css.matches('}').count(), rules, "css: {css}");
}

#[test]
fn main_frame_navigation_passes_its_own_url_as_source() {
    let shield = sample_shield();
    let url = "https://ads.example-adnet.test/landing";
    // Navigations to the ad host itself are first-party, so the `$third-party` rule does not apply.
    assert_eq!(shield.check(url, url, "document"), Decision::Allow);
    // An empty source counts as third-party (documented on `check`).
    assert_eq!(shield.check(url, "", "script"), Decision::Block);
}
