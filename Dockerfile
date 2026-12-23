# Dev image: build, test and run the browser without installing anything on the host.
# Use it through the Makefile (`make help`); docs/docker.md explains the setup.
# CEF (~1 GB), the cargo registry and the target dir are not in the image: they live in the
# bind-mounted cache directory (`CACHE` in the Makefile).

# ubuntu:24.04, pinned by digest (same release as the CI runners).
ARG BASE=ubuntu:24.04@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391
FROM ${BASE}

ARG DEBIAN_FRONTEND=noninteractive

# Build tools for cef-dll-sys (cmake, ninja, C++), the CEF runtime libraries, fonts,
# Xvfb + ImageMagick for `make smoke`, git, Python and xz for `make release`, and for GPUI (crates/chrome): xkbcommon/xcb and
# fontconfig headers, Vulkan loader and Mesa's software Vulkan driver (lavapipe) for Xvfb.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bzip2 \
        ca-certificates \
        cmake \
        curl \
        fonts-dejavu-core \
        g++ \
        git \
        imagemagick \
        libasound2t64 \
        libatk-bridge2.0-0t64 \
        libatk1.0-0t64 \
        libatspi2.0-0t64 \
        libc6-dev \
        libcairo2 \
        libcups2t64 \
        libdbus-1-3 \
        libexpat1 \
        libfontconfig-dev \
        libfreetype-dev \
        libgbm1 \
        libglib2.0-0t64 \
        libnspr4 \
        libnss3 \
        libpango-1.0-0 \
        libvulkan1 \
        libx11-6 \
        libx11-xcb-dev \
        libxcb1 \
        libxcomposite1 \
        libxdamage1 \
        libxext6 \
        libxfixes3 \
        libxkbcommon-dev \
        libxkbcommon-x11-dev \
        libxkbcommon0 \
        libxrandr2 \
        make \
        mesa-vulkan-drivers \
        ninja-build \
        pkg-config \
        procps \
        python3 \
        xauth \
        xvfb \
        xz-utils \
    && rm -rf /var/lib/apt/lists/*

# Rust toolchain from rust-toolchain.toml, installed system-wide and readable by any UID.
# At run time CARGO_HOME points into the cache; rustup and the toolchain stay here.
ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo/bin:$PATH
# x86_64 only. Update both together: sha256 of rustup-init for x86_64-unknown-linux-gnu.
ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
COPY rust-toolchain.toml /opt/toolchain/rust-toolchain.toml
RUN curl --proto '=https' --tlsv1.2 -sSf -o /tmp/rustup-init \
        "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
    && echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum -c - \
    && chmod +x /tmp/rustup-init \
    && CARGO_HOME=/opt/cargo /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain none \
    && cd /opt/toolchain \
    && CARGO_HOME=/opt/cargo rustup toolchain install \
    && CARGO_HOME=/opt/cargo rustup default "$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)" \
    && rm /tmp/rustup-init \
    && chmod -R a+rX /opt/rustup /opt/cargo \
    && rustc --version && cargo clippy --version && cargo fmt --version
