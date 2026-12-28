#!/usr/bin/env bash
# Builds what a release consists of: the Linux package with the current filter lists and its
# SHA256SUMS. Used by .github/workflows/release.yml and, without CI, by hand (`make release` runs
# it in the pinned Ubuntu image; docs/workflow.md, "Releasing"). Publishes nothing.
#
# Usage: scripts/release.sh [out-dir]   (default: dist)
# CEF_PATH as for every build (AGENTS.md). The filter lists are downloaded fresh each time.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "${1:-$root/dist}"
out=$(cd "${1:-$root/dist}" && pwd)
cd "$root"

# The archive must be what the tagged commit builds.
commit=$(git rev-parse HEAD)
changes=$(git status --porcelain --untracked-files=no)
[ -z "$changes" ] || {
  echo "uncommitted changes: a release is built from a commit" >&2
  exit 1
}

# The version the browser compares with later releases (app/src/new_version.rs): the tag.
# A trial build without one says so: SUVO_VERSION=none.
version=${SUVO_VERSION:-$(git describe --tags --exact-match --match 'v[0-9]*' 2>/dev/null || true)}
if [ "$version" = none ]; then
  unset SUVO_VERSION
elif [[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  export SUVO_VERSION=$version
else
  echo "no version like v0.1.0 or v0.1.0-beta.1 (found: \"$version\"): tag this commit and fetch the" \
    "tag, or set SUVO_VERSION=none for a trial build" >&2
  exit 1
fi

lists=$(mktemp -d)
trap 'rm -rf "$lists"' EXIT
DATA_DIR=$lists python3 scripts/fetch_filters.py
cargo build --release --locked -p suvo
FILTERS_DIR=$lists/filters scripts/package.sh "${CARGO_TARGET_DIR:-$root/target}/release" "$out"
(cd "$out" && sha256sum suvo-linux-x86_64.tar.xz | tee SHA256SUMS)
echo "built from $commit, version $version"
