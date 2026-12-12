//! Brings files in from outside the window, into the Send tray.
//!
//! * Finder's "Send with Nearwave" Quick Action starts the app with the selected files.
//!   If the app is already open, that second copy passes the files over a Unix socket
//!   in the user's own Caches folder and quits, and the open window comes to the front.
//! * The Share menu extension is sandboxed and can't do that. It writes the list of
//!   files into `incoming/` next to the socket (the one place its sandbox lets it
//!   write), then opens the app, which picks the list up.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui;

/// Files handed over by later launches, waiting for the window to pick them up.
#[derive(Default)]
pub struct Handoff {
    paths: Mutex<Vec<PathBuf>>,
    show: AtomicBool,
    ctx: OnceLock<egui::Context>,
}

impl Handoff {
    pub fn set_ctx(&self, ctx: egui::Context) {
        let _ = self.ctx.set(ctx);
    }

    /// Queues files for the window and brings it forward.
    fn deliver(&self, paths: Vec<PathBuf>) {
        self.paths.lock().unwrap_or_else(|e| e.into_inner()).extend(paths);
        self.show.store(true, Ordering::Relaxed);
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }

    /// The files handed over since the last call, and whether the window should come forward.
    pub fn take(&self) -> (Vec<PathBuf>, bool) {
        let paths = std::mem::take(&mut *self.paths.lock().unwrap_or_else(|e| e.into_inner()));
        (paths, self.show.swap(false, Ordering::Relaxed))
    }
}

fn folder() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("local.nearwave"))
}

fn socket_path() -> Option<PathBuf> {
    Some(folder()?.join("handoff.sock"))
}

/// Where the Share extension leaves lists of files: `<anything>.paths`, paths split by NUL.
fn incoming_dir() -> Option<PathBuf> {
    Some(folder()?.join("incoming"))
}

/// Reads and removes the lists the Share extension left.
fn take_incoming(dir: &std::path::Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut lists: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "paths"))
        .collect();
    lists.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut paths = Vec::new();
    for list in lists {
        if let Ok(bytes) = std::fs::read(&list) {
            paths.extend(split(&bytes));
        }
        let _ = std::fs::remove_file(&list);
    }
    paths
}

fn split(message: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(message)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Gives `paths` to a running copy. Returns false if none is running.
pub fn forward(paths: &[PathBuf]) -> bool {
    let Some(path) = socket_path() else { return false };
    let Ok(mut stream) = UnixStream::connect(&path) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let message: Vec<u8> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\0")
        .into_bytes();
    if stream.write_all(&message).is_err() || stream.shutdown(std::net::Shutdown::Write).is_err() {
        return false;
    }
    let mut ack = [0u8; 1];
    matches!(stream.read(&mut ack), Ok(1))
}

/// Starts taking files from later launches. Call after [`forward`] has returned false.
pub fn listen() -> Option<Arc<Handoff>> {
    let path = socket_path()?;
    let dir = path.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    // Nothing answered on it, so any socket file left there is from a copy that has quit.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).ok()?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).ok()?;

    let handoff = Arc::new(Handoff::default());

    // Lists from the Share extension, including any left before the app started.
    if let Some(incoming) = incoming_dir() {
        let _ = std::fs::create_dir_all(&incoming);
        let shared = handoff.clone();
        let _ = std::thread::Builder::new().name("incoming".into()).spawn(move || {
            loop {
                let paths = take_incoming(&incoming);
                if !paths.is_empty() {
                    shared.deliver(paths);
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        });
    }

    let shared = handoff.clone();
    std::thread::Builder::new()
        .name("handoff".into())
        .spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut message = Vec::new();
                if (&mut stream).take(1 << 20).read_to_end(&mut message).is_err() {
                    continue;
                }
                shared.deliver(split(&message));
                let _ = stream.write_all(&[1]);
            }
        })
        .ok()?;
    Some(handoff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_round_trip() {
        // Uses the real socket path, so skip if a copy of the app is running.
        if forward(&[]) {
            return;
        }
        let handoff = listen().expect("listen");
        let files = vec![PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/नोट्स.md")];
        assert!(forward(&files));
        let (paths, show) = handoff.take();
        assert_eq!(paths, files);
        assert!(show);
        let _ = std::fs::remove_file(socket_path().unwrap());
    }

    #[test]
    fn share_extension_lists_are_read_once() {
        let dir = std::env::temp_dir().join(format!("nearwave-incoming-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1.paths"), "/tmp/a.jpg\0/tmp/b c.pdf").unwrap();
        std::fs::write(dir.join("2.tmp"), "/tmp/half-written").unwrap();
        let paths = take_incoming(&dir);
        assert_eq!(paths, vec![PathBuf::from("/tmp/a.jpg"), PathBuf::from("/tmp/b c.pdf")]);
        assert!(take_incoming(&dir).is_empty());
        assert!(dir.join("2.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
