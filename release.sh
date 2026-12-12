#!/bin/sh
# Builds the download for a GitHub release: one app for Apple Silicon and Intel Macs,
# in a disk image with a shortcut to Applications.
#
#   ./release.sh   makes target/Nearwave-<version>.dmg
set -e
cd "$(dirname "$0")"

NAME=$(sed -n 's/^pub const APP_NAME: &str = "\(.*\)";/\1/p' src/main.rs)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null 2>&1
UNIVERSAL=1 ./bundle.sh

STAGE=target/dmg
DMG="target/$NAME-$VERSION.dmg"
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
ditto "target/release/$NAME.app" "$STAGE/$NAME.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "$NAME $VERSION" -srcfolder "$STAGE" -format UDZO -quiet "$DMG"

codesign --verify --deep --strict "$STAGE/$NAME.app"
echo "Architectures: $(lipo -archs "$STAGE/$NAME.app/Contents/MacOS/$NAME")"
shasum -a 256 "$DMG"
