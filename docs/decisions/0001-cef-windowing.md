# 0001 – CEF windowing: Views window, Alloy browser views, content view as overlay

- **Date:** 2026-12-14
- **Status:** accepted for the spike; the window/embedding part is superseded by [0002](0002-rust-ui-toolkit.md)
- **Deciders:** Jakob (with Claude Code, spike for issue #6)

## Context

The riskiest M1 assumption: one CEF window on Linux can host our browser chrome plus one or
more content browsers side by side, with the full Chromium DevTools. `cef` =158.1.1
(tauri-apps/cef-rs, CEF 158.0.7 / Chromium 158) gives two ways to build windows: CEF Views
(CEF's own cross-platform widget layer on top of Chromium's `views`/Aura) or a native window
(X11/GTK) that we create and parent browsers into ourselves.

## Decision

Use **CEF Views** with **Alloy-style** browser views:

- `window_create_top_level` creates the window (`MainWindowDelegate`, `app/src/cef_app.rs`).
  The window's default fill layout holds the chrome view.
- The content view is added with `Window::add_overlay_view(.., DockingMode::CUSTOM, ..)` and
  positioned with `OverlayController::set_bounds`; `on_layout_changed` recomputes the
  rectangle on resize (`app/src/layout.rs`, hard-coded for the spike: right of a 260 DIP
  sidebar, 10 DIP margins; later from `contentBounds`).
- All our browser views and the main window use `RuntimeStyle::ALLOY`: no Chrome toolbar,
  tab strip or menus inside our views; we draw the chrome ourselves.
- **DevTools** (F12, Ctrl+Shift+I, caught in `KeyboardHandler::on_pre_key_event`) open the
  full Chromium DevTools for the content view in their own top-level window.
- **Processes:** the same binary runs every Chromium sub-process; `execute_process` returns
  early for them (`app/src/main.rs`). The same `App` is passed to `execute_process` and
  `initialize`, so the custom scheme and the renderer handler exist in every process.
- **Profile:** `root_cache_path = $XDG_DATA_HOME/browser-dev` (fallback
  `~/.local/share/browser-dev`), `cache_path = <root>/profile`. Never the user's Chrome profile.
- `app/build.rs` adds an `$ORIGIN` rpath so `cargo run -p browser-app` finds `libcef.so`,
  which `cef-dll-sys` copies next to the binary in `target/<profile>/`.
- No `unsafe` in `app/`: the `wrap_*!` macros and wrappers of cef-rs keep it inside the crate,
  so the workspace-wide `unsafe_code = "deny"` needs no exception.

Why Views over a native window: no GTK/X11 dependency in our code, the same code works on
X11 and Wayland (Ozone), and CEF handles focus, DPI and resizing. Why an overlay for the
content view: Views has no absolute-position layout for normal children (fill or box only),
while overlays are made for absolutely positioned views and can host a `BrowserView`.

## What did not work (and the fixes)

- **DevTools crashed** (SIGSEGV in `ChromeBrowserWidget::Init`). CEF 158 always creates
  DevTools through Chrome's `DevToolsWindow`, i.e. as a *Chrome-style* browser, whatever
  `WindowInfo.runtime_style` says (window info is ignored for BrowserView-hosted browsers).
  A Chrome-style browser needs a Chrome-style window: we create the DevTools popup window
  with `window_runtime_style() == CHROME` and every other window as Alloy. Also return a
  popup `BrowserViewDelegate` from `delegate_for_popup_browser_view` so popups get a defined style.
- **`libcef.so` not found** on `cargo run`: fixed by the rpath above (instead of `LD_LIBRARY_PATH`).
- **Running as root in the container** fails with "Running as root without --no-sandbox is not
  supported". We do *not* turn the sandbox off in code: in the container we pass
  `--no-sandbox` on the command line (CEF reads Chromium switches from argv). No other switch
  was needed: no `--disable-gpu`, no SwiftShader flags; the GPU process logs a transient
  failure under Xvfb and Chromium falls back to software compositing on its own.

## Spike-only parts (chrome view, bridge)

Superseded by the founder's plan change (browser chrome in a Rust toolkit, spike in #25). They
work and are kept small, but nothing more will be invested:

- The chrome view loads `ui/dist` from `browser://chrome/` (standard, secure, CORS-enabled
  scheme; served only to the chrome browser, path traversal rejected, `app/src/scheme.rs`).
- Bridge transport: cef-rs's `CefMessageRouter` port. `cefQuery` is injected only into
  `browser://chrome` frames; the browser side also checks browser id, main frame and origin
  (`BridgeHandler`). The app injects a bootstrap script that sends `ready`; the reply is a
  hard-coded `state` (`app/src/bridge.rs`).
- Navigation rule: content views can never load `browser:`; the chrome view stays on its origin.

**What changes with a Rust UI:** the chrome becomes native toolkit widgets, not a CEF browser.
`browser://`, the scheme factory, the message router, the renderer-process handler and the
bootstrap script go away; commands become plain Rust calls. Still valid: CEF init and
sub-process handling, profile directory, Alloy content `BrowserView`s, DevTools windows,
keyboard handling. Still open: how the content browser is embedded in the toolkit's window.
Either CEF Views owns the top-level window and the toolkit draws into it (hard), or the
toolkit owns the window and CEF browsers are created as **native child windows**
(`WindowInfo` with a parent X11 window / no Views; on Wayland there is no foreign-window
parenting, so this needs X11/XWayland or off-screen rendering into a texture). That choice
belongs to #25.

**Update 2026-12-15:** decided in [0002](0002-rust-ui-toolkit.md): GPUI owns the window and
CEF renders off-screen into it (`crates/webview`, #35). Native child windows are not pursued.

## Consequences

- Overlays draw above everything in the window, so chrome UI that must cover the content
  (command bar palette, menus) cannot live in the chrome view; it needs its own overlay or
  the content view must hide while it is open.
- DevTools windows are Chrome-style; keep that in mind for hardening (Chrome-style code paths).
- Without any hardening, CEF contacts Google at startup (component updater, `dl.google.com`,
  `redirector.gvt1.com`, `www.google.com`); the hardening issue must stop this.
- Running headless needs `xvfb-run` and, as root, `--no-sandbox` on the command line.
