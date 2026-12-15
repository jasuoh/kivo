//! The browser chrome: sidebar, tabs, spaces, content card and command bar, drawn natively
//! with GPUI. It renders from a `browser_model::State` and emits `browser_model::Command`s;
//! it never talks to CEF (`docs/contracts/bridge.md`).

pub mod palette;
pub mod theme;
