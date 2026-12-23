# Spike: CEF with H.264 and AAC in a separate library (#131)

**Not built yet.** Answers one question for decision
[0012](../../docs/decisions/0012-video-codecs.md): can one CEF build play H.264 and AAC with one
`libffmpeg.so` and still start with another that lacks them?

## Run it

You need Ubuntu 22.04 or 24.04 on x86_64, at least 16 GB RAM (32 GB or more is better) and 200 GB of
free disk. CEF's docs give about 4 hours for download and build on 16 threads and 100 Mbit/s.

```bash
spikes/cef-codecs/build.sh fetch   # downloads the sources; asks for your password at the end
spikes/cef-codecs/build.sh build   # the long part
spikes/cef-codecs/build.sh test    # prints two lines
```

Everything goes to `~/kivo-cef` (set `WORK_DIR` to another new, empty folder if you like); delete that folder to undo it. After an
interruption run the same step again; `fetch` then downloads Chromium from the start, `build` goes on
where it stopped.

**On Windows:** install WSL 2 with `wsl --install -d Ubuntu-24.04` and clone the repository inside
Ubuntu, not under `/mnt/c`. WSL gets only half of the PC's RAM by default. To change that, put this in
`%UserProfile%\.wslconfig` (example for a 32 GB PC) and run `wsl --shutdown`:

```ini
[wsl2]
memory=28GB
swap=32GB
```

## Read the result

The gate is passed when the two lines read:

```text
without-codecs: CODECS h264=claimed/failed aac=claimed/failed vp9=claimed/decoded opus=claimed/decoded
with-codecs: CODECS h264=claimed/decoded aac=claimed/decoded vp9=claimed/decoded opus=claimed/decoded
```

`claimed` is what the browser tells sites, `decoded` is a real clip played or decoded. The wrong
claim in the first line is the known gap in decision 0012.

Do not publish the result: no codec licence covers it.

## Checked without a build (2026-12-23)

| What | Result |
|---|---|
| `build.sh test` on the official CEF 158.0.7 client build | H.264 and AAC `unclaimed/failed`, VP9 and Opus `claimed/decoded` |
| The same page in a Chromium 159 that has the codecs | all four `claimed/decoded` |
| Chromium's FFmpeg at the pinned revision | `is_component_ffmpeg` exists, meant for swapping the library |
| `fetch` and `build` | not run: too little disk on the machine that wrote them |
