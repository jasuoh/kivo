# 0013 – Kivo stays an X11 program for now

- **Date:** 2026-12-23
- **Status:** accepted (owner, 2026-12-23)
- **Deciders:** Jakob; trial and write-up by Claude Code

## Context

GPUI blurs the desktop behind a window only on its Wayland backend, and Kivo is built for X11
(XWayland in a Wayland session). To get the soft glass look on KDE, a native Wayland build was
tried in a container with KDE Plasma 5.27. It started and was blurred, but copy and paste between
pages and other programs failed. On GNOME the window is expected to have no title bar (not tried).

## Decision

Kivo keeps the X11 backend only. For the blur it sets one window property that KWin reads, also
under XWayland (`crates/chrome/src/blur.rs`, #137). The clipboard works there in both directions.

## Consequences

- Other desktops show the see-through ground without blur; "Turn off window transparency" makes it
  solid.
- Kivo needs XWayland on Wayland desktops. KDE Plasma and GNOME bring it.
- Tested in a container with KDE Plasma 5.27 and on plain X11 only: not on Plasma 6, GNOME, a real
  desktop or a real graphics card.
- Native Wayland comes back after the beta as #153, which lists what must work first.
