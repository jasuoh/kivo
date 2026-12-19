# Password-manager spike: a patched CEF 158 (issue #97)

**Uncompiled.** No file here was built: a CEF build needs a Chromium checkout
(150+ GB, `chromium.googlesource.com`), which the spike machine could not reach or
hold. Result and recommendation: `docs/decisions/0004-extensions.md`, section
"A+ spike (#97)".

What the patch does: our windowless (Alloy style) browsers become the tabs of one
window that the app owns, for Chromium's extension APIs. The app answers through a
new client handler; Chromium never opens a Chrome-style window.

| File | What |
|---|---|
| `patches/chrome_browser_extensions_tabs.patch` | Chromium side, 5 files, +105 lines, all behind `BUILDFLAG(ENABLE_CEF)` and a runtime check (`IsEnabled`): `tabs.query` appends our tabs, `tabs.create` and `windows.create` ask the app, `action.openPopup` asks the app. Applies with `patch -p0` to 158.0.8127.108 after CEF 8127's own `chrome_browser_extensions.patch` (checked with `--dry-run`) |
| `patches/cef/include/cef_extension_tabs_handler.h` | proposed public API: `CefExtensionTabsHandler` (`GetTabs`, `IsWindowFocused`, `OnCreateTab`, `OnOpenPopup`), plus the methods to add to `CefBrowserProcessHandler`, `CefBrowserHost` and `CefRequestContext` |
| `patches/cef/libcef/browser/chrome/extensions/extension_tabs.{h,cc}` | the glue: one `extensions::WindowController` with a stub `ui::BaseWindow` registered in `WindowControllerList` (so `windows.*` and "current window" find it), the tab list from the handler, tab and window values, popup URL lookup and `activeTab` grant |

Wiring on a CEF checkout (`chromium/src/cef`):

1. Copy `patches/cef/*` into `cef/`, add `extension_tabs.{h,cc}` to `libcef_static`
   sources in `cef/BUILD.gn`.
2. Copy the Chromium patch to `cef/patch/patches/` and add
   `{ 'name': 'chrome_browser_extensions_tabs' }` to `cef/patch/patch.cfg` after
   `chrome_browser_extensions`.
3. Add the three methods from the header comment to their classes, run
   `cef/tools/translator.sh` (C API and wrappers), bump the API version
   (`cef/docs/api_versioning.md`).
4. Build: `automate-git.py` as in `cef/docs/master_build_quick_start.md`, branch 8127.
5. App side (not written): regenerate the `cef` crate bindings for the new API,
   implement the handler in `crates/webview` (tabs and focus from `browser-model`,
   `OnCreateTab` through the page-URL rule, `OnOpenPopup` as a GPUI popover with a
   windowless browser that only the chrome creates).
