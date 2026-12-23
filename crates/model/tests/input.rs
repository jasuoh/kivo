use kivo_model::SearchEngine;

const DEFAULT_SEARCH_URL: &str = "https://duckduckgo.com/?q=";

/// [`kivo_model::resolve_input`] with the default search engine.
fn resolve_input(input: &str) -> String {
    kivo_model::resolve_input(input, SearchEngine::default())
}

fn search(q: &str) -> String {
    format!("{DEFAULT_SEARCH_URL}{q}")
}

#[test]
fn default_search_engine_is_duckduckgo() {
    assert_eq!(resolve_input("rust"), "https://duckduckgo.com/?q=rust");
}

#[test]
fn valid_http_and_https_urls_stay() {
    assert_eq!(
        resolve_input("https://example.org/"),
        "https://example.org/"
    );
    assert_eq!(
        resolve_input("http://example.org/a?b=c#d"),
        "http://example.org/a?b=c#d"
    );
    assert_eq!(
        resolve_input("  https://rust-lang.org  "),
        "https://rust-lang.org/"
    );
}

#[test]
fn scheme_is_case_insensitive_and_normalized() {
    assert_eq!(
        resolve_input("HTTPS://example.org/"),
        "https://example.org/"
    );
}

#[test]
fn about_blank_stays() {
    assert_eq!(resolve_input("about:blank"), "about:blank");
}

#[test]
fn empty_input_is_about_blank() {
    assert_eq!(resolve_input(""), "about:blank");
    assert_eq!(resolve_input("   "), "about:blank");
}

#[test]
fn bare_domain_gets_https() {
    assert_eq!(resolve_input("example.org"), "https://example.org/");
    assert_eq!(
        resolve_input("docs.rs/serde/latest?x=1"),
        "https://docs.rs/serde/latest?x=1"
    );
    assert_eq!(
        resolve_input("example.org:8443"),
        "https://example.org:8443/"
    );
}

#[test]
fn localhost_and_ipv4_get_http() {
    assert_eq!(resolve_input("localhost:5173"), "http://localhost:5173/");
    assert_eq!(resolve_input("127.0.0.1:8080/x"), "http://127.0.0.1:8080/x");
}

#[test]
fn plain_words_become_a_search() {
    assert_eq!(resolve_input("rust"), search("rust"));
    assert_eq!(
        resolve_input("rust borrow checker"),
        search("rust+borrow+checker")
    );
    assert_eq!(resolve_input("3.14"), search("3.14"));
    assert_eq!(resolve_input("a&b=c ü"), search("a%26b%3Dc+%C3%BC"));
}

#[test]
fn http_url_without_host_or_with_whitespace_becomes_a_search() {
    assert_eq!(resolve_input("https://"), search("https%3A%2F%2F"));
    assert_eq!(resolve_input("https:///x"), search("https%3A%2F%2F%2Fx"));
    assert_eq!(
        resolve_input("https://a b.org"),
        search("https%3A%2F%2Fa+b.org")
    );
}

#[test]
fn email_like_input_becomes_a_search() {
    assert_eq!(resolve_input("me@example.org"), search("me%40example.org"));
}

// Trust rules from docs/contracts/bridge.md: only http(s) and about:blank are ever produced.

#[test]
fn file_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("file:///etc/passwd"),
        search("file%3A%2F%2F%2Fetc%2Fpasswd")
    );
}

#[test]
fn javascript_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("javascript:alert(1)"),
        search("javascript%3Aalert%281%29")
    );
    assert_eq!(
        resolve_input("JavaScript:alert(1)"),
        search("JavaScript%3Aalert%281%29")
    );
}

#[test]
fn data_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("data:text/html,<b>x</b>"),
        search("data%3Atext%2Fhtml%2C%3Cb%3Ex%3C%2Fb%3E")
    );
}

#[test]
fn chrome_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("chrome://settings"),
        search("chrome%3A%2F%2Fsettings")
    );
}

#[test]
fn devtools_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("devtools://devtools/bundled/inspector.html"),
        search("devtools%3A%2F%2Fdevtools%2Fbundled%2Finspector.html")
    );
}

#[test]
fn browser_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("browser://chrome"),
        search("browser%3A%2F%2Fchrome")
    );
}

#[test]
fn view_source_scheme_becomes_a_search() {
    assert_eq!(
        resolve_input("view-source:https://example.org"),
        search("view-source%3Ahttps%3A%2F%2Fexample.org")
    );
}

#[test]
fn other_about_pages_become_a_search() {
    assert_eq!(resolve_input("about:config"), search("about%3Aconfig"));
}

#[test]
fn output_is_always_http_https_or_about_blank() {
    let inputs = [
        "file:///x",
        "javascript:x",
        "data:,x",
        "chrome://x",
        "devtools://x",
        "browser://x",
        "view-source:x",
        "ftp://x.org",
        "blob:https://x.org/1",
        "example.org",
        "x",
        "",
        "https://\u{0}x.org",
        "http://x.org\njavascript:x",
        "\\\\evil.org\\share",
        "  javascript:alert(1)",
        "\tjavascript:alert(1)",
        "http:/x",
        "[::1]",
        "[::1]:8080/x",
        "user@host",
        "user@host.org",
        "münchen.de",
        "example.org:99999",
        "[evil",
        "https://example.org/\u{202E}gpj.exe",
        "example.org\u{200B}",
        "https://:80",
        "https://@",
        "x\njavascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "HTTP:javascript:alert(1)",
        "https:evil.org",
        "https:\\\\evil.org",
        "x.org\\@evil.org",
    ];
    for input in inputs {
        let out = resolve_input(input);
        assert!(
            out.starts_with("https://") || out.starts_with("http://") || out == "about:blank",
            "{input:?} -> {out:?}"
        );
        assert!(
            !out.chars().any(|c| c.is_whitespace() || c.is_control()),
            "{input:?} -> {out:?}"
        );
    }
}

#[test]
fn ipv6_hosts_in_brackets_get_http() {
    assert_eq!(resolve_input("[::1]"), "http://[::1]/");
    assert_eq!(resolve_input("[::1]:8080/x"), "http://[::1]:8080/x");
    assert_eq!(resolve_input("[2001:db8::1]/a"), "http://[2001:db8::1]/a");
}

#[test]
fn invalid_bracketed_hosts_become_a_search() {
    assert_eq!(resolve_input("[::1"), search("%5B%3A%3A1"));
    assert_eq!(resolve_input("[not-ip]"), search("%5Bnot-ip%5D"));
    assert_eq!(resolve_input("[::1]x"), search("%5B%3A%3A1%5Dx"));
}

#[test]
fn idn_hosts_without_scheme_get_https() {
    assert_eq!(resolve_input("münchen.de"), "https://xn--mnchen-3ya.de/");
    assert_eq!(
        resolve_input("пример.рф/путь"),
        "https://xn--e1afmkfd.xn--p1ai/%D0%BF%D1%83%D1%82%D1%8C"
    );
}

#[test]
fn ports_above_65535_become_a_search() {
    assert_eq!(
        resolve_input("example.org:65535"),
        "https://example.org:65535/"
    );
    assert_eq!(
        resolve_input("example.org:65536"),
        search("example.org%3A65536")
    );
    assert_eq!(
        resolve_input("localhost:99999"),
        search("localhost%3A99999")
    );
}

#[test]
fn bidi_and_zero_width_characters_make_it_a_search() {
    for c in [
        '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}', '\u{200E}', '\u{200F}', '\u{200B}', '\u{200C}', '\u{200D}',
        '\u{FEFF}',
    ] {
        for input in [
            format!("https://example.org/{c}gpj.exe"),
            format!("example{c}.org"),
        ] {
            let out = resolve_input(&input);
            assert!(out.starts_with(DEFAULT_SEARCH_URL), "{input:?} -> {out:?}");
        }
    }
    assert_eq!(
        resolve_input("https://example.org/\u{202E}gpj.exe"),
        search("https%3A%2F%2Fexample.org%2F%E2%80%AEgpj.exe")
    );
}

#[test]
fn http_url_without_host_after_userinfo_and_port_becomes_a_search() {
    assert_eq!(resolve_input("https://:80"), search("https%3A%2F%2F%3A80"));
    assert_eq!(resolve_input("https://@"), search("https%3A%2F%2F%40"));
    assert_eq!(
        resolve_input("https://u@:80/x"),
        search("https%3A%2F%2Fu%40%3A80%2Fx")
    );
    assert_eq!(resolve_input("https://u@x.org:80/"), "https://u@x.org:80/");
    assert_eq!(resolve_input("http://[::1]:80/"), "http://[::1]/");
}

#[test]
fn javascript_after_a_newline_or_in_mixed_case_becomes_a_search() {
    assert_eq!(
        resolve_input("x\njavascript:alert(1)"),
        search("x%0Ajavascript%3Aalert%281%29")
    );
    assert_eq!(
        resolve_input("JaVaScRiPt:alert(1)"),
        search("JaVaScRiPt%3Aalert%281%29")
    );
}

// WHATWG parsing (the rules Chromium uses): the stored URL is the serialized one, so the model's
// idea of the host is the host Chromium loads.

#[test]
fn http_urls_that_whatwg_rejects_become_a_search() {
    assert_eq!(resolve_input("https://\\"), search("https%3A%2F%2F%5C"));
    assert_eq!(resolve_input("https://[x"), search("https%3A%2F%2F%5Bx"));
    assert_eq!(
        resolve_input("https://[::1]junk"),
        search("https%3A%2F%2F%5B%3A%3A1%5Djunk")
    );
    assert_eq!(
        resolve_input("https://x.org:99999"),
        search("https%3A%2F%2Fx.org%3A99999")
    );
}

#[test]
fn backslash_ends_the_host_like_in_chromium() {
    assert_eq!(
        resolve_input("https://x.org\\@evil.org"),
        "https://x.org/@evil.org"
    );
}

#[test]
fn http_scheme_without_two_slashes_or_with_empty_authority_becomes_a_search() {
    assert_eq!(resolve_input("https:evil.org"), search("https%3Aevil.org"));
    assert_eq!(
        resolve_input("https:/evil.org"),
        search("https%3A%2Fevil.org")
    );
    assert_eq!(
        resolve_input("http:\\\\evil.org"),
        search("http%3A%5C%5Cevil.org")
    );
    assert_eq!(resolve_input("https:///x"), search("https%3A%2F%2F%2Fx"));
    assert_eq!(
        resolve_input("https://\\x.org"),
        search("https%3A%2F%2F%5Cx.org")
    );
    assert_eq!(
        resolve_input("HTTP:javascript:alert(1)"),
        search("HTTP%3Ajavascript%3Aalert%281%29")
    );
}

#[test]
fn bare_host_with_backslash_becomes_a_search() {
    assert_eq!(
        resolve_input("x.org\\@evil.org"),
        search("x.org%5C%40evil.org")
    );
}

#[test]
fn http_urls_are_stored_serialized() {
    assert_eq!(resolve_input("HTTPS://EXAMPLE.org"), "https://example.org/");
    assert_eq!(
        resolve_input("https://example.org:443/"),
        "https://example.org/"
    );
    assert_eq!(
        resolve_input("https://münchen.de/ä"),
        "https://xn--mnchen-3ya.de/%C3%A4"
    );
}

#[test]
fn origins_ignore_path_and_user_info() {
    use kivo_model::origin;
    assert_eq!(origin("https://bank.example/a?b#c"), "https://bank.example");
    assert_eq!(
        origin("https://user:pw@bank.example:8443/"),
        "https://bank.example:8443"
    );
    assert_eq!(origin("http://bank.example/"), "http://bank.example");
    assert_eq!(
        origin("https://bücher.example/"),
        "https://xn--bcher-kva.example"
    );
    assert_eq!(origin("about:blank"), "about:blank");
    assert_eq!(origin("not a url"), "not a url");
}

#[test]
fn a_search_goes_to_the_chosen_engine_and_an_address_does_not() {
    let expected = [
        (
            SearchEngine::DuckDuckGo,
            "https://duckduckgo.com/?q=a%26b+c",
        ),
        (
            SearchEngine::Startpage,
            "https://www.startpage.com/sp/search?query=a%26b+c",
        ),
        (
            SearchEngine::Brave,
            "https://search.brave.com/search?q=a%26b+c",
        ),
        (SearchEngine::Kagi, "https://kagi.com/search?q=a%26b+c"),
        (
            SearchEngine::Google,
            "https://www.google.com/search?q=a%26b+c",
        ),
    ];
    assert_eq!(expected.map(|(engine, _)| engine), SearchEngine::ALL);
    for (engine, url) in expected {
        assert_eq!(kivo_model::resolve_input("a&b c", engine), url);
        assert_eq!(engine.search_url("a&b c"), url);
        assert_eq!(
            kivo_model::resolve_input("example.org", engine),
            "https://example.org/"
        );
    }
}
