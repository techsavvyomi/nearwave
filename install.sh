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

# The Quick Action: hand the files to the open app, or start it with them.
xml_escape() { sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g'; }
COMMAND=$(printf '%s' "APP=\"$APP\"
\"\$APP/Contents/MacOS/$NAME\" --forward \"\$@\" || open -a \"\$APP\" --args \"\$@\"" | xml_escape)
rm -rf "$ACTION"
mkdir -p "$ACTION/Contents"
cat > "$ACTION/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>NSServices</key>
  <array>
    <dict>
      <key>NSBackgroundColorName</key><string>background</string>
      <key>NSIconName</key><string>NSActionTemplate</string>
      <key>NSMenuItem</key><dict><key>default</key><string>Send with $NAME</string></dict>
      <key>NSMessage</key><string>runWorkflowAsService</string>
      <key>NSRequiredContext</key><dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict>
      <key>NSSendFileTypes</key><array><string>public.item</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
cat > "$ACTION/Contents/document.wflow" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AMApplicationBuild</key><string>534</string>
  <key>AMApplicationVersion</key><string>2.10</string>
  <key>AMDocumentVersion</key><string>2</string>
  <key>actions</key>
  <array>
    <dict>
      <key>action</key>
      <dict>
        <key>AMAccepts</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Optional</key><true/>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>AMActionVersion</key><string>2.0.3</string>
        <key>AMApplication</key><array><string>Automator</string></array>
        <key>AMParameterProperties</key>
        <dict>
          <key>COMMAND_STRING</key><dict/>
          <key>CheckedForUserDefaultShell</key><dict/>
          <key>inputMethod</key><dict/>
          <key>shell</key><dict/>
          <key>source</key><dict/>
        </dict>
        <key>AMProvides</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>ActionBundlePath</key><string>/System/Library/Automator/Run Shell Script.action</string>
        <key>ActionName</key><string>Run Shell Script</string>
        <key>ActionParameters</key>
        <dict>
          <key>COMMAND_STRING</key><string>$COMMAND</string>
          <key>CheckedForUserDefaultShell</key><true/>
          <key>inputMethod</key><integer>1</integer>
          <key>shell</key><string>/bin/zsh</string>
          <key>source</key><string></string>
        </dict>
        <key>BundleIdentifier</key><string>com.apple.RunShellScript</string>
        <key>CFBundleVersion</key><string>2.0.3</string>
        <key>CanShowSelectedItemsWhenRun</key><false/>
        <key>CanShowWhenRun</key><true/>
        <key>Category</key><array><string>AMCategoryUtilities</string></array>
        <key>Class Name</key><string>RunShellScriptAction</string>
        <key>InputUUID</key><string>$(uuidgen)</string>
        <key>Keywords</key><array><string>Shell</string><string>Script</string></array>
        <key>OutputUUID</key><string>$(uuidgen)</string>
        <key>UUID</key><string>$(uuidgen)</string>
        <key>UnlocalizedApplications</key><array><string>Automator</string></array>
        <key>arguments</key>
        <dict>
          <key>0</key><dict><key>default value</key><integer>0</integer><key>name</key><string>inputMethod</string><key>required</key><string>0</string><key>type</key><string>0</string><key>uuid</key><string>0</string></dict>
          <key>1</key><dict><key>default value</key><false/><key>name</key><string>CheckedForUserDefaultShell</string><key>required</key><string>0</string><key>type</key><string>0</string><key>uuid</key><string>1</string></dict>
          <key>2</key><dict><key>default value</key><string></string><key>name</key><string>source</string><key>required</key><string>0</string><key>type</key><string>0</string><key>uuid</key><string>2</string></dict>
          <key>3</key><dict><key>default value</key><string></string><key>name</key><string>COMMAND_STRING</string><key>required</key><string>0</string><key>type</key><string>0</string><key>uuid</key><string>3</string></dict>
          <key>4</key><dict><key>default value</key><string>/bin/sh</string><key>name</key><string>shell</string><key>required</key><string>0</string><key>type</key><string>0</string><key>uuid</key><string>4</string></dict>
        </dict>
        <key>conversionLabel</key><integer>0</integer>
        <key>isViewVisible</key><integer>1</integer>
        <key>location</key><string>309.000000:305.000000</string>
        <key>nibPath</key><string>/System/Library/Automator/Run Shell Script.action/Contents/Resources/Base.lproj/main.nib</string>
      </dict>
      <key>isViewVisible</key><integer>1</integer>
    </dict>
  </array>
  <key>connectors</key><dict/>
  <key>workflowMetaData</key>
  <dict>
    <key>applicationBundleIDsByPath</key><dict/>
    <key>applicationPaths</key><array/>
    <key>inputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>outputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>presentationMode</key><integer>15</integer>
    <key>processesInput</key><false/>
    <key>serviceInputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject</string>
    <key>serviceOutputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>serviceProcessesInput</key><false/>
    <key>systemImageName</key><string>NSActionTemplate</string>
    <key>useAutomaticInputType</key><false/>
    <key>workflowTypeIdentifier</key><string>com.apple.Automator.servicesMenu</string>
  </dict>
</dict>
</plist>
PLIST
/System/Library/CoreServices/pbs -update 2>/dev/null || true

echo "Installed $APP"
echo "Finder: Share > $NAME, and right-click > Quick Actions > Send with $NAME."
echo "If $NAME is missing from the Share menu: Share > Edit Extensions…, then turn on $NAME."
