#!/usr/bin/env bash
# install-emsdk.sh <version>: Emscripten in ~/emsdk, put on the job's PATH.
# The workflow caches ~/emsdk (actions/cache, keyed on the version), so this
# installs only on a miss. mymindstorm/setup-emsdk did it before, but its own
# cache ("actions-cache-folder") talks to a cache service GitHub has retired
# ("Cache service responded with 400"), so every run downloaded the SDK.
set -euo pipefail

version=$1
# emsdk's own scripts at the release tag for this SDK, checked by commit.
EMSDK_TAG=4.0.23
EMSDK_COMMIT=c0bb220cb6e6f4e0fabb6f6db9efd53390ef5e56
if [ "$version" != "$EMSDK_TAG" ]; then
  echo "install-emsdk.sh: emsdk is pinned for $EMSDK_TAG, asked for $version" >&2
  exit 1
fi
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir="$HOME/emsdk"

if [ ! -x "$dir/upstream/emscripten/emcc" ]; then
  "$here/retry.sh" 3 bash -c \
    "rm -rf '$dir' && git -c advice.detachedHead=false clone --quiet --depth 1 --branch '$EMSDK_TAG' https://github.com/emscripten-core/emsdk.git '$dir'"
fi
# On a cache hit too: the cached tree must be the pinned one.
head=$(git -C "$dir" rev-parse HEAD)
if [ "$head" != "$EMSDK_COMMIT" ]; then
  echo "install-emsdk.sh: emsdk is at $head, expected $EMSDK_COMMIT ($EMSDK_TAG)" >&2
  exit 1
fi
if [ ! -x "$dir/upstream/emscripten/emcc" ]; then
  "$here/retry.sh" 3 "$dir/emsdk" install "$version"
fi
# Writes ~/emsdk/.emscripten (absolute paths, the same every run) and is
# cheap, so it runs on a hit too.
"$dir/emsdk" activate "$version" >/dev/null

{
  echo "$dir"
  echo "$dir/upstream/emscripten"
} >> "${GITHUB_PATH:-/dev/null}"
{
  echo "EMSDK=$dir"
  echo "EM_CONFIG=$dir/.emscripten"
} >> "${GITHUB_ENV:-/dev/null}"
"$dir/upstream/emscripten/emcc" --version | head -1
