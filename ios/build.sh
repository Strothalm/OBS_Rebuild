#!/bin/bash
# Baut mlgrt-Broadcast für iPadOS (Gerät + Simulator). Läuft auf macOS (GitHub Actions oder eigener Mac).
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
BUILD=${GITHUB_RUN_NUMBER:-1}
export IPHONEOS_DEPLOYMENT_TARGET=15.0
mkdir -p dist
bundle() { # $1 = target, $2 = Plattformname, $3 = Ziel-.app
  local app=$3
  rm -rf "$app"; mkdir -p "$app"
  cp "target/$1/release/mlgrt-broadcast" "$app/"
  sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" -e "s/__PLATFORM__/$2/" ios/Info.plist > "$app/Info.plist"
  plutil -convert binary1 "$app/Info.plist"
  cp ios/icons/*.png "$app/"
  printf 'APPL????' > "$app/PkgInfo"
}
cargo build --release --target aarch64-apple-ios
# Simulator-Build mit Symbolen (für Stack-Mitschnitte im Test).
CARGO_PROFILE_RELEASE_STRIP=none cargo build --release --target aarch64-apple-ios-sim
bundle aarch64-apple-ios iPhoneOS dist/device/Payload/mlgrt-Broadcast.app
bundle aarch64-apple-ios-sim iPhoneSimulator dist/sim/mlgrt-Broadcast.app
# Simulator-Builds brauchen eine (Ad-hoc-)Signatur, Geräte-Builds werden beim Installieren signiert.
codesign --force --sign - --timestamp=none dist/sim/mlgrt-Broadcast.app
(cd dist/device && rm -f ../mlgrt-Broadcast.ipa && zip -qry ../mlgrt-Broadcast.ipa Payload)
ls -la dist
