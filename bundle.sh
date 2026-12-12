#!/bin/sh
# Builds the app (named by APP_NAME in src/main.rs) in target/release.
# install.sh runs this, then installs the app. UNIVERSAL=1 builds one app for both
# Apple Silicon and Intel Macs (release.sh uses it).
set -e
cd "$(dirname "$0")"

# Rust from rustup may not be on PATH until the next terminal window.
[ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
  echo "Nearwave needs Rust. Install it from https://rustup.rs, then run this again."
  exit 1
fi
if ! xcode-select -p >/dev/null 2>&1; then
  echo "Nearwave needs the Xcode command line tools. Run: xcode-select --install"
  echo "When they are installed, run this again."
  exit 1
fi

if [ "$UNIVERSAL" = 1 ]; then
  ARCHS="arm64 x86_64"
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
else
  ARCHS=$(uname -m)
  cargo build --release
fi

NAME=$(sed -n 's/^pub const APP_NAME: &str = "\(.*\)";/\1/p' src/main.rs)
BIN=$(sed -n 's/^name = "\(.*\)"/\1/p' Cargo.toml | head -1)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ID="local.$BIN"
APP="target/release/$NAME.app"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
if [ "$UNIVERSAL" = 1 ]; then
  lipo -create "target/aarch64-apple-darwin/release/$BIN" "target/x86_64-apple-darwin/release/$BIN" \
    -output "$APP/Contents/MacOS/$NAME"
else
  cp "target/release/$BIN" "$APP/Contents/MacOS/$NAME"
fi

ICON_KEY=""
if [ -f assets/AppIcon.icns ]; then
  cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
  ICON_KEY="<key>CFBundleIconFile</key><string>AppIcon</string>"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$ID</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  $ICON_KEY
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key>
  <string>$NAME finds nearby phones and sends and receives files with them over your Wi-Fi.</string>
  <key>NSBonjourServices</key>
  <array>
    <string>_FC9F5ED42C8A._tcp</string>
  </array>
</dict>
</plist>
PLIST

# The Share menu entry ("Nearwave" next to AirDrop), a small Swift app extension.
EXT="$APP/Contents/PlugIns/${NAME}Share.appex"
mkdir -p "$EXT/Contents/MacOS" "$EXT/Contents/Resources"
SLICES=""
mkdir -p target/share
for ARCH in $ARCHS; do
  swiftc -O -module-name "${NAME}Share" -parse-as-library -application-extension \
    -target "$ARCH-apple-macos11.0" -framework AppKit \
    -Xlinker -e -Xlinker _NSExtensionMain \
    share/ShareViewController.swift -o "target/share/${NAME}Share-$ARCH"
  SLICES="$SLICES target/share/${NAME}Share-$ARCH"
done
lipo -create $SLICES -output "$EXT/Contents/MacOS/${NAME}Share"
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$EXT/Contents/Resources/AppIcon.icns"
cat > "$EXT/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$ID.share</string>
  <key>CFBundleExecutable</key><string>${NAME}Share</string>
  <key>CFBundlePackageType</key><string>XPC!</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  $ICON_KEY
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSExtension</key>
  <dict>
    <key>NSExtensionPointIdentifier</key><string>com.apple.share-services</string>
    <key>NSExtensionPrincipalClass</key><string>ShareViewController</string>
    <key>NSExtensionAttributes</key>
    <dict>
      <key>NSExtensionActivationRule</key>
      <dict>
        <key>NSExtensionActivationSupportsFileWithMaxCount</key><integer>500</integer>
        <key>NSExtensionActivationSupportsImageWithMaxCount</key><integer>500</integer>
        <key>NSExtensionActivationSupportsMovieWithMaxCount</key><integer>500</integer>
      </dict>
    </dict>
  </dict>
</dict>
</plist>
PLIST

# Sign with the certificate from make-signing-cert.sh if it is there, so macOS keeps
# its firewall, local network and folder permissions from one build to the next.
# Otherwise sign ad-hoc, and macOS asks again after each rebuild.
SIGN="Nearwave Local Signing"
if ! security find-certificate -c "$SIGN" >/dev/null 2>&1; then
  SIGN=-
  echo "Signing ad-hoc. Run ./make-signing-cert.sh once so macOS stops asking for permissions again after rebuilds."
fi
# The extension first, with its sandbox entitlement; then the app around it.
codesign --force --sign "$SIGN" --entitlements share/Entitlements.plist "$EXT"
codesign --force --sign "$SIGN" "$APP"
echo "Built $APP"
