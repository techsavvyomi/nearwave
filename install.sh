#!/bin/sh
# Builds Nearwave, installs it in /Applications, and adds it to Finder:
#   * the Share menu (Share > Nearwave, next to AirDrop)
#   * right-click > Quick Actions > Send with Nearwave
#
#   ./install.sh            build and install (run it again after git pull to update)
#   ./install.sh uninstall  remove all of the above
set -e
cd "$(dirname "$0")"

NAME=$(sed -n 's/^pub const APP_NAME: &str = "\(.*\)";/\1/p' src/main.rs)
BIN=$(sed -n 's/^name = "\(.*\)"/\1/p' Cargo.toml | head -1)
ID="local.$BIN"
BUILT="target/release/$NAME.app"
APP="/Applications/$NAME.app"
ACTION="$HOME/Library/Services/Send with $NAME.workflow"
MARKER="$HOME/Library/Application Support/$NAME/quick-action-added"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

quit_app() {
  if pgrep -x "$NAME" >/dev/null; then
    osascript -e "tell application id \"$ID\" to quit" >/dev/null 2>&1 || true
    sleep 1
  fi
}

if [ "$1" = "uninstall" ]; then
  quit_app
  pluginkit -r "$APP/Contents/PlugIns/${NAME}Share.appex" 2>/dev/null || true
  [ -d "$APP" ] && "$LSREGISTER" -u "$APP" 2>/dev/null || true
  rm -rf "$APP" "$ACTION"
  rm -f "$MARKER"
  rmdir "$(dirname "$MARKER")" 2>/dev/null || true
  /System/Library/CoreServices/pbs -update 2>/dev/null || true
  echo "Removed $APP and the Finder entries."
  exit 0
fi

# Once: a signing certificate, so macOS keeps its permissions from build to build.
security find-certificate -c "Nearwave Local Signing" >/dev/null 2>&1 || ./make-signing-cert.sh
./bundle.sh

quit_app
rm -rf "$APP"
cp -R "$BUILT" "$APP"
# Only the installed copy should be offered in Finder.
"$LSREGISTER" -u "$BUILT" 2>/dev/null || true
pluginkit -r "$BUILT/Contents/PlugIns/${NAME}Share.appex" 2>/dev/null || true
"$LSREGISTER" -f "$APP"
pluginkit -a "$APP/Contents/PlugIns/${NAME}Share.appex"
pluginkit -e use -i "$ID.share"

# Nearwave adds its Quick Action itself when it opens. Installing asks for it, so
# forget any earlier removal, then open the app to add it now.
rm -f "$MARKER"
open "$APP"

echo "Installed $APP"
echo "Finder: Share > $NAME, and right-click > Quick Actions > Send with $NAME."
echo "If $NAME is missing from the Share menu: Share > Edit Extensions…, then turn on $NAME."
