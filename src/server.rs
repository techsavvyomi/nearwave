//! Small HTTP server that the phone talks to.
//!
//! The phone scans the QR code shown on the Mac, which opens
//! `http://<mac-ip>:<port>/?k=<key>` in its browser. Every API call must carry the
//! same key, so only a phone that scanned the current code can send or receive.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const PHONE_PAGE: &str = include_str!("../web/index.html");
const EXPIRED_PAGE: &str = include_str!("../web/expired.html");

/// The phone pages, with the app name filled in.
fn page(template: &str) -> String {
    template.replace("{{APP}}", crate::APP_NAME)
}
const PREFERRED_PORT: u16 = 8787;

/// A file on the Mac that the phone may download.
pub struct SharedFile {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub downloads: u32,
}

/// A file the phone sent to the Mac.
pub struct ReceivedFile {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub from: String,
    pub at: SystemTime,
    /// Set for shared text and links (then `path` is empty).
    pub text: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    ToMac,
    ToPhone,
}

/// A transfer that is in progress right now.
pub struct Transfer {
    pub name: String,
    pub direction: Direction,
    /// For downloads: which shared file is being sent.
    pub file_id: Option<u64>,
    pub done: u64,
    pub total: u64,
    pub started: Instant,
}

impl Transfer {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64) as f32 }
    }

    /// Bytes per second so far.
    pub fn speed(&self) -> f64 {
        let secs = self.started.elapsed().as_secs_f64();
        if secs < 0.3 { 0.0 } else { self.done as f64 / secs }
    }
}

/// A phone (or any browser) that used the current key recently.
pub struct Device {
    pub kind: String,
    pub last_seen: Instant,
}

/// Everything shared between the window and the server threads.
pub struct State {
    pub mac_name: String,
    key: Mutex<String>,
    save_dir: Mutex<PathBuf>,
    pub outbox: Mutex<Vec<SharedFile>>,
    pub inbox: Mutex<Vec<ReceivedFile>>,
    pub transfers: Mutex<HashMap<u64, Transfer>>,
    pub devices: Mutex<HashMap<IpAddr, Device>>,
    next_id: AtomicU64,
    ctx: OnceLock<egui::Context>,
}

/// Locks a mutex, recovering the data if another thread panicked while holding it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    pub fn new(save_dir: PathBuf) -> Self {
        Self {
            mac_name: computer_name(),
            key: Mutex::new(random_key()),
            save_dir: Mutex::new(save_dir),
            outbox: Mutex::default(),
            inbox: Mutex::default(),
            transfers: Mutex::default(),
            devices: Mutex::default(),
            next_id: AtomicU64::new(1),
            ctx: OnceLock::new(),
        }
    }

    pub fn set_ctx(&self, ctx: egui::Context) {
        let _ = self.ctx.set(ctx);
    }

    pub(crate) fn repaint(&self) {
        if let Some(ctx) = self.ctx.get() {
            ctx.request_repaint();
        }
    }

    pub(crate) fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn key(&self) -> String {
        lock(&self.key).clone()
    }

    /// Makes a new key: phones that scanned the old code lose access.
    pub fn new_key(&self) {
        *lock(&self.key) = random_key();
        lock(&self.devices).clear();
    }

    pub fn save_dir(&self) -> PathBuf {
        lock(&self.save_dir).clone()
    }

    pub fn set_save_dir(&self, dir: PathBuf) {
        *lock(&self.save_dir) = dir;
    }

    /// Adds files the phone can download. Folders are skipped; returns how many were skipped.
    pub fn share_paths(&self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let mut skipped = 0;
        let mut outbox = lock(&self.outbox);
        for path in paths {
            let Ok(meta) = fs::metadata(&path) else {
                skipped += 1;
                continue;
            };
            if !meta.is_file() {
                skipped += 1;
                continue;
            }
            if outbox.iter().any(|f| f.path == path) {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            outbox.push(SharedFile {
                id: self.next_id(),
                name,
                path,
                size: meta.len(),
                downloads: 0,
            });
        }
        skipped
    }

    fn key_matches(&self, given: &str) -> bool {
        let key = lock(&self.key);
        let (a, b) = (key.as_bytes(), given.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    fn seen(&self, ip: Option<IpAddr>, user_agent: &str) {
        let Some(ip) = ip else { return };
        let mut devices = lock(&self.devices);
        let is_new = !devices.contains_key(&ip);
        devices.insert(
            ip,
            Device {
                kind: device_kind(user_agent).into(),
                last_seen: Instant::now(),
            },
        );
        drop(devices);
        if is_new {
            self.repaint();
        }
    }

    fn set_progress(&self, id: u64, done: u64) {
        if let Some(t) = lock(&self.transfers).get_mut(&id) {
            t.done = done;
        }
        self.repaint();
    }

    fn end_transfer(&self, id: u64) {
        lock(&self.transfers).remove(&id);
        self.repaint();
    }
}

/// Starts the server on its own threads and returns the port it listens on.
pub fn start(state: Arc<State>) -> Result<u16, String> {
    let server = Server::http(("0.0.0.0", PREFERRED_PORT))
        .or_else(|_| Server::http(("0.0.0.0", 0)))
        .map_err(|e| e.to_string())?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|a| a.port())
        .ok_or("server has no IP address")?;
    thread::Builder::new()
        .name("http".into())
        .spawn(move || {
            for request in server.incoming_requests() {
                let state = state.clone();
                thread::spawn(move || handle(&state, request));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(port)
}

fn handle(state: &Arc<State>, request: Request) {
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let params = parse_query(query);
    let key_ok = params.get("k").is_some_and(|k| state.key_matches(k));
    let ip = request.remote_addr().map(|a| a.ip());
    let user_agent = header(&request, "User-Agent").unwrap_or_default();
    let method = request.method().clone();

    if path == "/" && method == Method::Get {
        let html = page(if key_ok { PHONE_PAGE } else { EXPIRED_PAGE });
        let status = if key_ok { 200 } else { 403 };
        return reply(request, text(&html, "text/html; charset=utf-8", status));
    }
    if !key_ok {
        return reply(request, json(r#"{"error":"expired"}"#.into(), 403));
    }
    state.seen(ip, &user_agent);

    if method == Method::Get && path == "/api/state" {
        reply(request, json(state_json(state), 200));
    } else if method == Method::Get && path.starts_with("/api/download/") {
        download(state, request, &path["/api/download/".len()..]);
    } else if method == Method::Post && path == "/api/upload" {
        let name = params.get("name").map(String::as_str).unwrap_or("");
        upload(state, request, &clean_name(name), device_kind(&user_agent));
    } else {
        reply(request, json(r#"{"error":"not found"}"#.into(), 404));
    }
}

fn state_json(state: &State) -> String {
    let files: Vec<String> = lock(&state.outbox)
        .iter()
        .map(|f| {
            format!(
                r#"{{"id":{},"name":{},"size":{}}}"#,
                f.id,
                json_str(&f.name),
                f.size
            )
        })
        .collect();
    format!(
        r#"{{"mac":{},"files":[{}]}}"#,
        json_str(&state.mac_name),
        files.join(",")
    )
}

fn upload(state: &Arc<State>, mut request: Request, name: &str, from: &str) {
    let expected = request.body_length().map(|n| n as u64);
    let id = state.next_id();
    let dir = state.save_dir();
    let part = dir.join(format!(".{id}.sharebymac-part"));

    lock(&state.transfers).insert(
        id,
        Transfer {
            name: name.into(),
            direction: Direction::ToMac,
            file_id: None,
            done: 0,
            total: expected.unwrap_or(0),
            started: Instant::now(),
        },
    );
    state.repaint();

    let received = (|| -> io::Result<u64> {
        fs::create_dir_all(&dir)?;
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&part)?);
        let reader = request.as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        let mut last_update = Instant::now();
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            if last_update.elapsed() > Duration::from_millis(100) {
                state.set_progress(id, done);
                last_update = Instant::now();
            }
        }
        out.flush()?;
        Ok(done)
    })();
    state.end_transfer(id);

    let size = match received {
        Ok(n) if expected.is_none_or(|e| e == n) => n,
        Ok(_) => {
            let _ = fs::remove_file(&part);
            return reply(request, json(r#"{"error":"upload cut off"}"#.into(), 400));
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            let msg = format!(r#"{{"error":{}}}"#, json_str(&e.to_string()));
            return reply(request, json(msg, 500));
        }
    };

    // Choose the final name while holding the inbox lock, so two uploads with the
    // same name cannot pick the same path.
    let mut inbox = lock(&state.inbox);
    let target = unique_path(&dir, name);
    if let Err(e) = fs::rename(&part, &target) {
        drop(inbox);
        let _ = fs::remove_file(&part);
        let msg = format!(r#"{{"error":{}}}"#, json_str(&e.to_string()));
        return reply(request, json(msg, 500));
    }
    let saved_as = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    inbox.push(ReceivedFile {
        name: saved_as.clone(),
        path: target,
        size,
        from: from.into(),
        at: SystemTime::now(),
        text: None,
    });
    drop(inbox);
    state.repaint();
    reply(
        request,
        json(format!(r#"{{"ok":true,"name":{}}}"#, json_str(&saved_as)), 200),
    );
}

fn download(state: &Arc<State>, request: Request, id: &str) {
    let found = id.parse::<u64>().ok().and_then(|id| {
        lock(&state.outbox)
            .iter()
            .find(|f| f.id == id)
            .map(|f| (f.id, f.name.clone(), f.path.clone()))
    });
    let Some((file_id, name, path)) = found else {
        return reply(request, json(r#"{"error":"not shared any more"}"#.into(), 404));
    };
    let (file, size) = match File::open(&path).and_then(|f| Ok((f.metadata()?.len(), f))) {
        Ok((size, f)) => (f, size),
        Err(_) => return reply(request, json(r#"{"error":"file is gone"}"#.into(), 404)),
    };

    let transfer_id = state.next_id();
    lock(&state.transfers).insert(
        transfer_id,
        Transfer {
            name: name.clone(),
            direction: Direction::ToPhone,
            file_id: Some(file_id),
            done: 0,
            total: size,
            started: Instant::now(),
        },
    );
    state.repaint();

    let ascii_name: String = name
        .chars()
        .map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' { c } else { '_' })
        .collect();
    let disposition = format!(
        "attachment; filename=\"{ascii_name}\"; filename*=UTF-8''{}",
        urlencoding::encode(&name)
    );
    let headers = vec![
        make_header("Content-Type", mime_type(&name)),
        make_header("Content-Disposition", &disposition),
        make_header("Cache-Control", "no-store"),
    ];
    let body = ProgressReader {
        inner: file,
        state: state.clone(),
        transfer_id,
        file_id,
        done: 0,
        total: size,
        last_update: Instant::now(),
    };
    // Send a real Content-Length (not chunked) so the phone can show download progress.
    let response = Response::new(StatusCode(200), headers, body, Some(size as usize), None)
        .with_chunked_threshold(usize::MAX);
    let _ = request.respond(response);
}

/// Wraps a file being sent to the phone, to show progress on the Mac.
struct ProgressReader {
    inner: File,
    state: Arc<State>,
    transfer_id: u64,
    file_id: u64,
    done: u64,
    total: u64,
    last_update: Instant,
}

impl Read for ProgressReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.done += n as u64;
        if self.last_update.elapsed() > Duration::from_millis(100) {
            self.state.set_progress(self.transfer_id, self.done);
            self.last_update = Instant::now();
        }
        Ok(n)
    }
}

impl Drop for ProgressReader {
    fn drop(&mut self) {
        if self.done >= self.total {
            if let Some(f) = lock(&self.state.outbox).iter_mut().find(|f| f.id == self.file_id) {
                f.downloads += 1;
            }
        }
        self.state.end_transfer(self.transfer_id);
    }
}

// ---------------------------------------------------------------------------
// Helpers

fn reply<R: Read>(request: Request, response: Response<R>) {
    let _ = request.respond(response);
}

fn make_header(field: &str, value: &str) -> Header {
    Header::from_bytes(field.as_bytes(), value.as_bytes())
        .unwrap_or_else(|_| Header::from_bytes(&b"X-Bad-Header"[..], &b"1"[..]).unwrap())
}

fn text(body: &str, content_type: &str, status: u16) -> Response<io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(status)
        .with_header(make_header("Content-Type", content_type))
        .with_header(make_header("Cache-Control", "no-store"))
}

fn json(body: String, status: u16) -> Response<io::Cursor<Vec<u8>>> {
    text(&body, "application/json", status)
}

fn header(request: &Request, name: &'static str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_owned())
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| {
            let decode = |s: &str| {
                urlencoding::decode(s)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| s.to_owned())
            };
            (decode(k), decode(v))
        })
        .collect()
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Turns a name sent by the phone into a safe file name (no folders, no hidden files).
pub(crate) fn clean_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == ':' { '-' } else { c })
        .collect();
    name = name.trim().trim_start_matches('.').trim().to_owned();
    // Keep it well under the 255-byte limit of macOS file names.
    while name.len() > 200 {
        name.pop();
    }
    if name.is_empty() {
        "file".into()
    } else {
        name
    }
}

/// `photo.jpg` -> `photo.jpg`, or `photo (1).jpg` if that is taken, and so on.
pub(crate) fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .expect("ran out of numbers")
}

fn mime_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("zip") => "application/zip",
        Some("apk") => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

fn device_kind(user_agent: &str) -> &'static str {
    if user_agent.contains("Android") {
        "Android phone"
    } else if user_agent.contains("iPhone") {
        "iPhone"
    } else if user_agent.contains("iPad") {
        "iPad"
    } else if user_agent.contains("Windows") {
        "Windows PC"
    } else if user_agent.contains("Macintosh") {
        "Mac"
    } else {
        "Browser"
    }
}

fn random_key() -> String {
    let mut bytes = [0u8; 12];
    if File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_err()
    {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        bytes.copy_from_slice(&nanos.to_le_bytes()[..12]);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn computer_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\a\\photo.jpg"), "photo.jpg");
        assert_eq!(clean_name(".hidden"), "hidden");
        assert_eq!(clean_name(".."), "file");
        assert_eq!(clean_name(""), "file");
        assert_eq!(clean_name("a:b.txt"), "a-b.txt");
        assert_eq!(clean_name("फोटो.jpg"), "फोटो.jpg");
        assert!(clean_name(&"x".repeat(500)).len() <= 200);
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_str("a\"b\\c\n"), r#""a\"b\\c\n""#);
    }

    /// Sends one HTTP request and returns (status, body).
    fn http(port: u16, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        use std::net::TcpStream;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: test\r\nUser-Agent: Mozilla/5.0 (Linux; Android 14)\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let status = String::from_utf8_lossy(&raw[9..12]).parse().unwrap();
        (status, raw[split + 4..].to_vec())
    }

    #[test]
    fn phone_can_send_and_receive() {
        let dir = std::env::temp_dir().join(format!("sharebymac-test-{}", random_key()));
        fs::create_dir_all(&dir).unwrap();
        let state = Arc::new(State::new(dir.join("inbox")));
        let port = start(state.clone()).unwrap();
        let k = state.key();

        // Without the key: the expired page and no API access.
        assert_eq!(http(port, "GET", "/", b"").0, 403);
        assert_eq!(http(port, "GET", "/api/state?k=wrong", b"").0, 403);
        let (status, page) = http(port, "GET", &format!("/?k={k}"), b"");
        assert_eq!(status, 200);
        let page = String::from_utf8_lossy(&page);
        assert!(page.contains(crate::APP_NAME) && !page.contains("{{APP}}"));

        // Phone -> Mac, with a hostile name and a name clash.
        let up = format!("/api/upload?k={k}&name=..%2F..%2Fhello%20world.txt");
        assert_eq!(http(port, "POST", &up, b"first").0, 200);
        assert_eq!(http(port, "POST", &up, b"second").0, 200);
        let inbox = dir.join("inbox");
        assert_eq!(fs::read(inbox.join("hello world.txt")).unwrap(), b"first");
        assert_eq!(fs::read(inbox.join("hello world (1).txt")).unwrap(), b"second");
        assert_eq!(lock(&state.inbox).len(), 2);
        assert_eq!(lock(&state.inbox)[0].from, "Android phone");
        let leftovers = fs::read_dir(&inbox)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with("-part"))
            .count();
        assert_eq!(leftovers, 0);

        // Mac -> phone.
        let shared = dir.join("फोटो \"one\".bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&shared, &data).unwrap();
        assert_eq!(state.share_paths([shared.clone(), dir.clone()]), 1, "folder is skipped");
        let id = lock(&state.outbox)[0].id;
        let (_, listing) = http(port, "GET", &format!("/api/state?k={k}"), b"");
        let listing = String::from_utf8(listing).unwrap();
        assert!(listing.contains(r#""name":"फोटो \"one\".bin""#), "{listing}");
        let (status, body) = http(port, "GET", &format!("/api/download/{id}?k={k}"), b"");
        assert_eq!(status, 200);
        assert!(body == data, "download differs: {} vs {} bytes", body.len(), data.len());
        assert_eq!(lock(&state.outbox)[0].downloads, 1);
        assert!(lock(&state.transfers).is_empty());
        assert_eq!(http(port, "GET", &format!("/api/download/999?k={k}"), b"").0, 404);

        // A new code locks the old one out.
        state.new_key();
        assert_eq!(http(port, "GET", &format!("/api/state?k={k}"), b"").0, 403);

        fs::remove_dir_all(&dir).unwrap();
    }
}
