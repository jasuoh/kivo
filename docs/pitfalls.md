# Pitfalls

Real incidents only, append-only. No speculation, no general advice: if it did not happen
in this repo, it does not go here. Newest entry at the bottom.

Format:

```markdown
## YYYY-MM-DD – short title

- **Symptom:** what we saw (error text, behavior)
- **Cause:** what actually caused it
- **Fix:** what we changed (PR/commit)
- **Prevent:** rule, check or test that stops it from happening again (optional)
```

## 2026-12-15 – Two green PRs broke main together

- **Symptom:** after #38 (Rust chrome) and #42 (WHATWG URLs) were merged one after the other, the
  `rust` job on `main` failed: three `browser-chrome` tests expected `https://example.org`, the
  model now returned `https://example.org/`.
- **Cause:** each PR was green against its own base and they had no textual conflict; #42's CI ran
  before #38 was on `main`. Before merging #42 only `cargo test -p browser-model` was run on the
  combination.
- **Fix:** #46 updated the three assertions.
- **Prevent:** when `main` has moved since a PR's last CI run, merge `origin/main` into the branch
  and run the whole-repository test command (AGENTS.md section 2) before merging, not only the
  PR's own crate.

## 2026-12-15 – Every CEF `set_preference` failed silently

- **Symptom:** `set_preference` returned 0 with an empty error for every hardening preference,
  although `has_preference` and `can_set_preference` returned 1; none of them took effect (#49).
- **Cause:** cef-rs `CefString::default()` converts to a null `cef_string_t*`. Passed as the
  `string_byref` error out-parameter, it makes CEF's C-to-C++ wrapper return 0 without calling
  `SetPreference` at all.
- **Fix:** #52 passes a pointer to a real, empty `cef_string_t` (`call_with_error` in
  `crates/webview/src/runtime.rs`) and reads every preference back after setting it.
- **Prevent:** never pass `CefString::default()` as a CEF out-parameter; the test
  `error_out_parameter_is_never_null_and_is_read_back` guards `call_with_error`.
