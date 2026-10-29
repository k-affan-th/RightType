#!/bin/bash
# SPIKE, UNTESTED. Builds build/RightTypeSpike.app (needs Xcode Command Line Tools: xcode-select --install).
set -euo pipefail
cd "$(dirname "$0")"
APP="build/RightTypeSpike.app"
rm -rf build
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
swiftc -O -o "$APP/Contents/MacOS/RightTypeSpike" main.swift Controller.swift \
  -framework Cocoa -framework InputMethodKit
cp Info.plist "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"
codesign --force --sign - "$APP"
echo "built: $PWD/$APP"
