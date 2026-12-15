# 0002 – Rust UI toolkit for the browser chrome: GPUI, CEF content via off-screen rendering

- **Date:** 2026-12-15
- **Status:** accepted (founder, 2026-12-15)
- **Deciders:** Jakob (with Claude Code, spike for issue #25)

## Context

Founder decision 2026-12-14: everything we write ourselves is Rust, so the Svelte chrome (`ui/`)
is replaced by a Rust UI toolkit. Chromium content still comes from CEF (`cef` =158.1.1,
CEF 158.0.7). The Arc/Zen look needs things drawn *over* and *around* web content: a rounded
content card with margin and shadow, and a floating command bar above the page. Decision
[0001](0001-cef-windowing.md) (issue #6) already showed that a natively parented CEF view
draws above everything in its window ("airspace"), so overlays need off-screen rendering or
extra overlay windows, and that Wayland cannot parent foreign windows at all.

Candidates (issue order): Iced, GPUI, Slint, Freya. Criteria, in order: (1) CEF embedding incl.
focus and keyboard, (2) Arc/Zen look, (3) performance and memory, (4) maturity, docs, license.

## How CEF gets into a Rust-drawn window (toolkit-independent)

- **Mode A, native child window.** `WindowInfo::default().set_as_child(xid, &Rect)` (cef-rs
  `window_info.rs`; on Linux `cef_window_handle_t` is the X11 XID, `c_ulong`). Every candidate
  can hand out its X11 window through `raw-window-handle` (Iced and Freya via winit, GPUI's
  `Window`, Slint's `window().window_handle()`). Fast (Chromium composites itself), but
  nothing can be drawn over the page (no command bar overlay, no rounded clip), X11/XWayland
  only, and focus moves between two native windows. **Not built in this spike**: 0001 already
  measured the airspace problem with CEF Views, and mode B worked in all four toolkits.
- **Mode B, off-screen rendering (OSR).** `Settings.windowless_rendering_enabled = 1`,
  `WindowInfo { windowless_rendering_enabled: 1 }`, and a `RenderHandler` that reports the
  card size in `view_rect` and receives frames in `on_paint` (BGRA, `width*height*4`, dirty
  rects). Input goes back with `BrowserHost::send_mouse_move_event`,
  `send_mouse_click_event`, `send_mouse_wheel_event`, `send_key_event` (RAWKEYDOWN/KEYUP
  with a Windows VK code, plus CHAR events carrying the UTF-16 character) and `set_focus`.
  These host calls may be made from any thread; CEF re-posts them to its UI thread.
  `was_resized()` after the card changes size.
- **Threading used in the spike:** `multi_threaded_message_loop = 1` (Linux and Windows only):
  CEF runs its own UI thread, `on_paint` copies the frame into an `Arc<Mutex<Frame>>` and wakes
  the toolkit, which never has to pump CEF. **macOS does not support this flag**; there the
  toolkit's main loop must call `do_message_loop_work()` (with `external_message_pump = 1` and
  `on_schedule_message_pump_work`). Every candidate offers a main-thread timer or task for
  that, but it was not exercised here.
- **Zero-copy path (`on_accelerated_paint`, `shared_texture_enabled = 1`).** cef-rs ships
  `osr_texture_import` (feature `accelerated_osr`) that copies CEF's shared texture
  (Linux DMA-BUF via Vulkan external memory, Windows D3D11 shared handle, macOS IOSurface via
  Metal) into a **wgpu 30** texture. Not testable here (no GPU, Chromium falls back to software
  compositing); the CPU path below was used everywhere.
- Shared spike code: `spikes/rust-ui/cef-osr/` (init, subprocesses via the same binary,
  OSR browser, input helpers, a stats thread that prints CEF paints/s, frames handed to the
  toolkit per second, process-tree RSS/PSS and CPU). Each toolkit spike is ~220–300 lines.

## Setup and method

Container without display or GPU: Xvfb 1440x900x24, Mesa llvmpipe/lavapipe (software GL and
Vulkan), CEF with `--no-sandbox --disable-gpu --disable-gpu-compositing`, release builds,
window 1280x800, sidebar 220 px, card 10 px margin (1040x780 web view). Test page served
locally (`spikes/rust-ui/testpage/`): text input, 200-paragraph scrolling page, two CSS
animations and a rAF counter; `static.html` is the same page without animations (idle).
Input driven with `xdotool` (`spikes/rust-ui/drive.sh`): click the page input, type
`hello cef`, press Ctrl+L, type into the command bar, Escape, wheel-scroll; the page logs
`input=` / `keydown` / `scrollY=` to the console, which CEF forwards to our log.
Numbers from `spikes/rust-ui/measure.sh` (last 3 seconds of a 20 s run).

**Read the numbers relatively.** All rendering, the toolkit's included, runs on the CPU here
(llvmpipe), so CPU% mostly measures how much each renderer redraws. RSS sums double-count
shared pages; PSS is the fairer total. "Frames/s" counts web frames handed to the toolkit
(for Iced: frames whose texture upload completed); presentation was not vsync-verified.

## Results

Baseline, CEF OSR alone without any toolkit window: idle PSS 273 MiB (main process RSS
192 MiB), CPU 2–4 %; animated page 60 paints/s, PSS 284 MiB, CPU 25–30 %. BGRA→RGBA copy of
a 1040x780 frame: ~1.1 ms per frame.

| | Iced 0.14 | GPUI 0.3 | Slint 1.19 | Freya 0.4.3 |
|---|---|---|---|---|
| Renderer here | wgpu (lavapipe) | wgpu (lavapipe) | femtovg GL (llvmpipe); also software | Skia GL (llvmpipe) |
| Builds/runs headless | yes | yes, after two fixes (below) | yes | yes, after `apt install libegl-dev libgl-dev libgles-dev` |
| OSR frame in rounded card | yes (`image` + `border_radius`, container clip) | yes (`img` in `rounded().overflow_hidden()` div) | yes (`Rectangle { border-radius; clip }`) | yes (`rect().corner_radius().overflow(Clip)`) |
| Floating command bar over page | yes (`stack`, stock `text_input`) | yes (absolute div; **no stock text input**, typed text kept in state) | yes (stock `LineEdit`) | yes (absolute rect, stock `Input`) |
| Typing into page input | yes | yes | yes | yes |
| Ctrl+L caught by chrome, not page | yes | yes | yes | yes |
| Mouse click, wheel scroll | yes | yes | yes | yes |
| Web frames shown (page animating, CEF 60/s) | **42–50/s** | 60/s | 60/s | 60/s |
| CPU, page animating (4 cores = 400 %) | ~310 % | **81–88 %** | 261–274 % (software renderer: 43–44 %) | 118–122 % |
| CPU, idle page | ~30 % | **8–12 %** | 13–15 % | 7–10 % |
| Idle PSS of process tree | 421 MiB | 415 MiB | 399 MiB (software renderer: 295 MiB) | 419 MiB |
| Main process RSS idle (CEF browser process + toolkit) | 358 MiB | 354 MiB | 341 MiB (software: 212 MiB) | 351 MiB |
| Release binary | 27 MB | 40 MB | 32 MB | 35 MB |
| UI written in | Rust (Elm-style update/view) | Rust (Tailwind-like builder) | `.slint` DSL + Rust glue | Rust (builder + hooks) |
| License | MIT | Apache-2.0 | GPL-3.0-only **or** Slint Royalty-free 2.0 **or** Slint Software 3.0 (commercial) | MIT (Skia bindings MIT, Skia BSD-3) |

Most of the ~150 MiB above the CEF-only baseline is the GPU driver and renderer stack (llvmpipe
or lavapipe and wgpu/GL in the main process), not the toolkit: Slint with its software renderer
adds only ~20 MiB. On a real GPU this part shrinks to the driver's share.

Screenshots (not committed, `.playwright-cli/` is git-ignored): `spike-iced.png`,
`spike-gpui.png`, `spike-slint.png`, `spike-freya.png`.

### Against the criteria

1. **CEF embedding.** All four pass the CPU OSR path equally: it is toolkit-independent glue
   (copy frame, draw image, forward events). Differences are in the *zero-copy* future:
   Slint 1.19 has an `unstable-wgpu-30` integration (bring your own wgpu device with
   required features, show a `wgpu::Texture` as an `Image`), which matches cef-rs's wgpu 30
   importer exactly. GPUI renders with wgpu **31** on Linux/Windows (needs a port of the
   ~small importer) and with Metal on macOS, where it already has a `surface()` element for
   `CVPixelBuffer` (IOSurface-backed, used for Zed's screen sharing). Iced uses wgpu 27, Freya
   Skia/GL (would need GL/EGL dmabuf import). Keyboard: in OSR the toolkit sees every key
   first, so chrome shortcuts are trivial everywhere; we own the key → VK/CHAR mapping (IME is
   untested and needs `ime_set_composition`/`ime_commit_text` later).
2. **Arc/Zen look.** GPUI and Freya make rounded cards, shadows, absolute overlays and
   animations easiest in plain Rust; GPUI also has drag and drop, focus handling and window
   background blur (`WindowBackgroundAppearance::Blurred` where the compositor allows it);
   Freya has Skia effects (blur) and the richest stock component set. Slint does it
   declaratively and well (drop shadows, animations, states) but in its own DSL. Iced can do
   it, but `image` border radius is only "around the bounding box" and every effect is more
   code.
3. **Performance.** GPUI redraws the least (lowest CPU animated and idle) and kept 60 fps.
   Freya next. Slint's GL renderer was expensive on llvmpipe, its software renderer cheap
   (partial redraw). Iced 0.14 uploads images asynchronously (`image::allocate`), which in
   this setup capped the web view at 42–50 fps and cost the most CPU; a custom `shader`
   widget with a persistent texture would fix it, at more code.
4. **Maturity, docs, license.** Iced: stable-ish 0.x, good docs, MIT. GPUI: pre-1.0, breaking
   releases, docs improving (gpui.rs), proven by Zed, Apache-2.0. Slint: 1.x, excellent docs,
   commercial company behind it; license terms below. Freya: 0.x by essentially one
   maintainer, 0.6 alpha already changes APIs, MIT.

**Slint licensing, precisely.** The crate is `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0
OR LicenseRef-Slint-Software-3.0`. For a closed or non-GPL desktop app the royalty-free
license applies if we (a) show the `AboutSlint` widget in an About screen reachable from the
top-level menu (or in the splash screen), or (b) put the "Made with Slint" badge on a public
page, preferably the download page. It forbids embedded systems, distributing Slint alone, and
shipping an application that exposes Slint's APIs (e.g. a Slint-based extension API).
Otherwise GPL-3.0 (our whole app GPL) or a paid Slint Software license.

## What did not work (and the fixes)

- **Iced: the web view stayed white.** Iced 0.14 decodes/uploads image handles
  asynchronously; a new `Handle` every frame was never drawn. Fix: `image::allocate(handle)`
  and swap the displayed handle when the allocation completes. A 16 ms polling timer also kept
  llvmpipe at ~190 % CPU on an idle page; replaced by a wake-driven subscription.
- **GPUI did not compile on the repo toolchain (1.97):** it uses `std::mem::DropGuard`, stable
  only in a newer release; GPUI "tracks the latest stable Rust". The spike pins 1.100.1 in
  `spikes/rust-ui/gpui/rust-toolchain.toml`. Adopting GPUI means bumping the repo toolchain.
- **GPUI opened no window and logged nothing:** `gpui_platform` depends on
  `gpui_platform_linux` with `default-features = false`; without its `x11`/`wayland`
  feature GPUI silently runs **headless**. Fix: `gpui_platform = { features = ["x11"] }`.
  GPUI has no text input widget; production would use `gpui-component` (Apache-2.0) or port
  the ~900-line `input.rs` example.
- **Freya failed to link** without `libEGL`/`libGL`/`libGLESv2` dev symlinks; first layout
  also grew the card every frame because the `on_sized` area (margin included) was fed back
  into the card size. Fix: fill-sized card, `on_sized` only resizes CEF.
- **CEF made outbound requests** to `www.google.com`, `dl.google.com`, `*.gvt1.com` (component
  updater and friends) in every run, blocked by the sandbox proxy. The spike does not apply
  `crates/hardening`; the real app must (anti-goal: no requests the user did not cause).
- Mode A, the accelerated-paint path and IME were not exercised (no GPU, time-box).

## Decision

Build the chrome with **GPUI**, embedding CEF content views in **mode B (OSR)**: CPU
`on_paint` + `RenderImage` first (measured 60 fps, ~1 ms copy), zero-copy later via
`on_accelerated_paint` (Linux: port cef-rs's DMA-BUF importer to GPUI's wgpu 31; macOS:
IOSurface → `CVPixelBuffer` → GPUI `surface()`). Runner-up: **Slint**, if GPUI's churn or
missing widgets hurt more than expected and the team accepts the `.slint` DSL and the
royalty-free attribution terms.

Why GPUI: all-Rust UI code (founder decision), the cheapest redraws of the four, 60 fps with
the web view animating, Arc/Zen-style styling, animation and drag-and-drop in the box,
permissive license, and a production user (Zed) that exercises the same needs (custom
chrome, overlays, keyboard-first commands).

## Consequences

- Repo toolchain moves from 1.97 to current stable (1.100) and has to follow GPUI's MSRV.
- Pin `gpui`/`gpui_platform` exactly and budget for API breaks on upgrades; enable the
  `x11` (and later `wayland`) feature explicitly and assert a window opened at startup.
- Text input, command palette list and focus rings come from `gpui-component` or our own
  code; record its license in `THIRD_PARTY_NOTICES.md` when added.
- We own OSR input translation (keys → VK/CHAR, IME, drag and drop into the page, cursor
  changes via `on_cursor_change`, popups via `on_popup_show`/`PaintElementType::POPUP`,
  DPI via `screen_info`).
- **macOS:** no `multi_threaded_message_loop`; drive CEF with `external_message_pump` from
  GPUI's main thread. Use `on_accelerated_paint` IOSurfaces (zero-copy) shown through GPUI's
  `surface()` element; GPUI renders with Metal natively. CEF on macOS also needs the app
  bundle layout and helper apps (`cef` crate's `bundle-cef-app`).
- **Linux:** OSR works the same on X11 and Wayland (no foreign-window parenting needed),
  which removes 0001's X11/XWayland restriction for content views.
- Licenses to record once chosen: `gpui`, `gpui_platform*` (Apache-2.0), `cef` (Apache-2.0 OR
  MIT), CEF/Chromium (BSD-3 and others, `CREDITS.html` in the CEF distribution).
