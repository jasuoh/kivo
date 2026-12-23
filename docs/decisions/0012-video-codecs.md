# 0012 – H.264 and AAC come from a library the user chooses to load

- **Date:** 2026-12-23
- **Status:** accepted as the direction (owner, 2026-12-23, #131); shipping it depends on the build
  gate and the legal check below
- **Deciders:** Jakob; research and write-up by Claude Code

## Context

Many video sites and most streaming services need H.264 and AAC. The official CEF builds have
neither: CEF's own `cefsimple` 158.0.7 fails to decode both without any Kivo code, while VP9, AV1
and Opus work (`spikes/cef-codecs/build.sh test <CEF client build>`). FFmpeg is linked into
`libcef.so` there, so no switch, setting or extra file adds the codecs. We need our own CEF build.

Shipping the decoders ourselves needs patent licences. Via LA's terms, read only in search
excerpts because via-la.com was not reachable (check at the source before relying on them):
H.264 is free for the first 100,000 units a year, then $0.20 each; AAC costs $15,000 once ($1,000
for entities with at most 15 staff and under $1 million revenue) plus $0.98 per unit at first. AAC
has a separate PC software price that Via LA must approve; we do not know it.

## Decision

We build CEF with codec support and FFmpeg as a separate `libffmpeg.so`
(`proprietary_codecs=true ffmpeg_branding=Chrome is_component_ffmpeg=true`, HEVC switched off). Kivo ships that
library without the H.264 and AAC decoders. When the user agrees, Kivo loads a full one from a third
party, much as Vivaldi does on Linux. The beta (#120) does not wait for this and documents the gap.

Not chosen: shipping the decoders under our own licence (AAC's price per copy; ask Via LA for the
PC software price before ruling it out for good); a stranger's CEF build (trust, no
licence); the operating system's decoders (CEF issue 3559: no AAC, and Windows and macOS only).

## Consequences

- We build CEF for every update instead of downloading it. #97 (password managers) needs the
  same machine: 32 threads, 64 GB RAM and 300 GB SSD for regular use.
- **First gate:** `spikes/cef-codecs/`. If the libraries cannot be swapped, decide again.
- **Known gap:** Chromium decides at compile time what it claims
  (`media/base/supported_types.cc`), so this build claims H.264 and AAC even with the reduced
  library, and sites would send video that fails. Release builds need a small patch that asks the
  loaded library.
- **Open:** a source whose library matches our Chromium version at every update; how the full
  library is loaded from the user's folder. Next to `libcef.so` it should be found: Chromium's build
  gives it an `$ORIGIN` search path.
- **Legal:** loading the decoders separately is expected to avoid the licence fees, not known to.
  `libcef.so` also keeps H.264 code outside FFmpeg (parsers, hardware decoding, OpenH264's encoder).
  Codec support would also add HEVC, which has other patent pools, so the build turns it off.
  A lawyer checks both before anything ships. Test builds are not published.
