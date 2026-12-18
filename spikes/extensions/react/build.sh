#!/usr/bin/env bash
# Builds the React test page and React Developer Tools from a local facebook/react checkout
# (no CDN, no Chrome Web Store), as in the #19 spike (facebook/react@9b68ed6, Node 22, yarn 1).
# Writes testpage/react-app.js (git-ignored) and prints the unpacked extension directory.
# Usage: build.sh <path-to-facebook-react-checkout>
set -eu
react=$(cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
# Google Closure Compiler fails when the JVM prints these options on stderr.
unset JAVA_TOOL_OPTIONS _JAVA_OPTIONS
(cd "$react" && yarn install --frozen-lockfile --ignore-scripts && yarn build-for-devtools-prod)
(cd "$react/packages/react-devtools-extensions" && yarn install --frozen-lockfile --ignore-scripts && yarn build:chrome)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/node_modules"
for p in react react-dom scheduler; do ln -s "$react/build/oss-experimental/$p" "$work/node_modules/$p"; done
cp "$here/app.js" "$work/app.js"
(cd "$work" && npx -y esbuild@0.24.0 app.js --bundle --preserve-symlinks \
  --define:process.env.NODE_ENV='"development"' --outfile="$here/../testpage/react-app.js")
echo "extension: $react/packages/react-devtools-extensions/chrome/build/unpacked"
