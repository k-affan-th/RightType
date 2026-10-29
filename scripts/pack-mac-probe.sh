#!/bin/sh
# Pack macos/probe into rt-mac-probe.zip (keeps the run.sh exec bit).
# Usage: scripts/pack-mac-probe.sh [out.zip]   Then: gh release create ... out.zip
set -e
out="${1:-rt-mac-probe.zip}"
git archive --format=zip --prefix=rt-mac-probe/ -o "$out" HEAD:macos/probe
echo "wrote $out"
