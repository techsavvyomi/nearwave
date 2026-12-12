//! The Finder Quick Action: right-click files, then Quick Actions > Send with Nearwave.
//!
//! The app adds it the first time it runs from an Applications folder, and keeps it
//! pointing at the app if the app moves. Someone who deletes it doesn't get it back.

use std::io;
use std::path::{Path, PathBuf};

use crate::APP_NAME;

/// Adds or updates the Quick Action, on a background thread.
pub fn ensure() {
    let _ = std::thread::Builder::new().name("quick-action".into()).spawn(|| {
        let Some(home) = dirs::home_dir() else { return };
        let Some(exe) = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok()) else { return };
        let Some(app) = installed_app(&exe, &home) else { return };
        if update(&home, &app, &exe).unwrap_or(false) {
            // So Finder shows it now, not after the next login.
            let _ = std::process::Command::new("/System/Library/CoreServices/pbs").arg("-update").status();
        }
    });
}

/// The .app around `exe`, if it is installed in /Applications or ~/Applications. Anywhere
/// else (the disk image, a quarantine copy, a build folder) may be gone tomorrow.
fn installed_app(exe: &Path, home: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    let installed = app.starts_with("/Applications") || app.starts_with(home.join("Applications"));
    (is_bundle && installed).then(|| app.to_path_buf())
}

fn workflow_path(home: &Path) -> PathBuf {
    home.join("Library/Services").join(format!("Send with {APP_NAME}.workflow"))
}

/// Remembers that the Quick Action was added once, so a deleted one stays deleted.
fn marker_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support").join(APP_NAME).join("quick-action-added")
}

/// Writes the Quick Action if it is missing for the first time, or points somewhere else.
/// True if it wrote anything.
fn update(home: &Path, app: &Path, exe: &Path) -> io::Result<bool> {
    let workflow = workflow_path(home);
    let marker = marker_path(home);
    let document = document(app, exe);
    let document_path = workflow.join("Contents/document.wflow");
    if workflow.exists() {
        if std::fs::read_to_string(&document_path).is_ok_and(|d| d == document) {
            mark(&marker)?;
            return Ok(false);
        }
    } else if marker.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(workflow.join("Contents"))?;
    std::fs::write(workflow.join("Contents/Info.plist"), INFO.replace("@NAME@", &xml_escape(APP_NAME)))?;
    std::fs::write(&document_path, document)?;
    mark(&marker)?;
    Ok(true)
}

fn mark(marker: &Path) -> io::Result<()> {
    if !marker.exists() {
        std::fs::create_dir_all(marker.parent().unwrap_or(Path::new("/")))?;
        std::fs::write(marker, b"")?;
    }
    Ok(())
}

/// The shell script the Quick Action runs: hand the files to the open app, or start it with them.
fn command(app: &Path, exe: &Path) -> String {
    format!(
        "APP={}\nEXE={}\n\"$EXE\" --forward \"$@\" || open -a \"$APP\" --args \"$@\"",
        shell_quote(app),
        shell_quote(exe)
    )
}

fn document(app: &Path, exe: &Path) -> String {
    DOCUMENT.replace("@COMMAND@", &xml_escape(&command(app, exe)))
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>NSServices</key>
  <array>
    <dict>
      <key>NSBackgroundColorName</key><string>background</string>
      <key>NSIconName</key><string>NSActionTemplate</string>
      <key>NSMenuItem</key><dict><key>default</key><string>Send with @NAME@</string></dict>
      <key>NSMessage</key><string>runWorkflowAsService</string>
      <key>NSRequiredContext</key><dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict>
      <key>NSSendFileTypes</key><array><string>public.item</string></array>
    </dict>
  </array>
</dict>
</plist>
"#;

/// An Automator workflow with one "Run Shell Script" action, files passed as arguments.
const DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
          <key>COMMAND_STRING</key><string>@COMMAND@</string>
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
        <key>InputUUID</key><string>5D3B1C1E-2A4F-4B6E-9C1D-0E7A2F4B6C01</string>
        <key>Keywords</key><array><string>Shell</string><string>Script</string></array>
        <key>OutputUUID</key><string>5D3B1C1E-2A4F-4B6E-9C1D-0E7A2F4B6C02</string>
        <key>UUID</key><string>5D3B1C1E-2A4F-4B6E-9C1D-0E7A2F4B6C03</string>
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
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nearwave-qa-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_installed_copies_add_it() {
        let home = Path::new("/Users/alex");
        let app = |exe: &str| installed_app(Path::new(exe), home);
        let system = app("/Applications/Nearwave.app/Contents/MacOS/Nearwave");
        assert_eq!(system.as_deref(), Some(Path::new("/Applications/Nearwave.app")));
        assert!(app("/Applications/Utilities/Nearwave.app/Contents/MacOS/Nearwave").is_some());
        assert!(app("/Users/alex/Applications/Nearwave.app/Contents/MacOS/Nearwave").is_some());
        assert!(app("/Volumes/Nearwave 0.1.0/Nearwave.app/Contents/MacOS/Nearwave").is_none());
        let translocated = "/private/var/folders/x/T/AppTranslocation/1234/d/Nearwave.app/Contents/MacOS/Nearwave";
        assert!(app(translocated).is_none());
        assert!(app("/Users/alex/nearwave/target/release/Nearwave.app/Contents/MacOS/Nearwave").is_none());
        assert!(app("/Users/alex/nearwave/target/debug/nearwave").is_none());
    }

    #[test]
    fn added_once_kept_up_to_date_and_left_deleted() {
        let home = temp_home("life");
        let app = Path::new("/Applications/Nearwave.app");
        let exe = app.join("Contents/MacOS/Nearwave");
        let workflow = workflow_path(&home);
        let read = || std::fs::read_to_string(workflow.join("Contents/document.wflow")).unwrap();

        assert!(update(&home, app, &exe).unwrap(), "first launch adds it");
        assert!(workflow.join("Contents/Info.plist").exists());
        assert!(read().contains("APP='/Applications/Nearwave.app'"));
        assert!(!update(&home, app, &exe).unwrap(), "nothing to do the second time");

        let moved = Path::new("/Users/alex/Applications/Nearwave.app");
        assert!(update(&home, moved, &moved.join("Contents/MacOS/Nearwave")).unwrap(), "follows the app");
        assert!(read().contains("/Users/alex/Applications/Nearwave.app"));

        std::fs::remove_dir_all(&workflow).unwrap();
        assert!(!update(&home, app, &exe).unwrap(), "stays deleted");
        assert!(!workflow.exists());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn workflow_is_valid_and_quotes_odd_paths() {
        let home = temp_home("quote");
        let app = Path::new("/Applications/Tom's <Apps> & \"more\"/Nearwave.app");
        let exe = app.join("Contents/MacOS/Nearwave");
        update(&home, app, &exe).unwrap();
        let workflow = workflow_path(&home);
        for file in ["Contents/Info.plist", "Contents/document.wflow"] {
            let lint = std::process::Command::new("plutil").arg("-lint").arg(workflow.join(file)).output().unwrap();
            assert!(lint.status.success(), "{file}: {}", String::from_utf8_lossy(&lint.stdout));
        }
        // The script Automator runs is exactly ours, and the shell reads the paths back intact.
        let script = std::process::Command::new("plutil")
            .args(["-extract", "actions.0.action.ActionParameters.COMMAND_STRING", "raw", "-o", "-"])
            .arg(workflow.join("Contents/document.wflow"))
            .output()
            .unwrap();
        let script = String::from_utf8(script.stdout).unwrap();
        assert_eq!(script.trim_end(), command(app, &exe));
        let first_line = script.lines().next().unwrap();
        let echoed = std::process::Command::new("/bin/zsh")
            .arg("-c")
            .arg(format!("{first_line}\nprintf %s \"$APP\""))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(echoed.stdout).unwrap(), app.to_string_lossy());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
