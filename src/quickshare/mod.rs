//! Quick Share (Google's Nearby Share) for the Mac.
//!
//! * Receiving: the Mac announces itself on the Wi-Fi with mDNS, so it shows up in
//!   the phone's normal Quick Share sheet. Nothing to install on the phone.
//! * Sending: phones that are advertising show up as nearby devices. Android only
//!   advertises after a Bluetooth signal macOS apps can't send, so we also show a
//!   Quick Share QR code: scanning it makes the phone advertise, and we connect.
//!
//! The protocol is documented in NearDrop's PROTOCOL.md (github.com/grishka/NearDrop).

mod conn;
mod crypto;
mod discovery;
mod inbound;
mod outbound;
mod proto;
mod wire;

use std::collections::HashSet;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use mdns_sd::ServiceDaemon;

pub use wire::DeviceKind;

use crate::server::{State, lock};
use conn::Event;
use crypto::QrKey;

/// A device that is advertising Quick Share on this network.
#[derive(Clone)]
pub struct NearbyDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub addrs: Vec<SocketAddr>,
    /// It appeared because it scanned our QR code.
    pub via_qr: bool,
}

/// Someone wants to send us something; waiting for Accept or Decline.
pub struct Request {
    pub id: u64,
    pub from: String,
    pub kind: DeviceKind,
    pub pin: String,
    pub files: Vec<(String, u64)>,
    pub texts: Vec<String>,
    respond: Sender<Event>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SendState {
    Connecting,
    /// Waiting for the phone to accept. Shows the PIN.
    Waiting(String),
    Sending,
    Done,
    Declined,
    Failed(String),
    Cancelled,
}

impl SendState {
    pub fn finished(&self) -> bool {
        matches!(self, Self::Done | Self::Declined | Self::Failed(_) | Self::Cancelled)
    }
}

/// One outgoing transfer, as the window shows it.
pub struct Outgoing {
    pub id: u64,
    pub to: String,
    pub kind: DeviceKind,
    pub files: Vec<String>,
    pub state: SendState,
    pub done: u64,
    pub total: u64,
    pub started: Instant,
    cancelled: Arc<AtomicBool>,
    wake: Option<Sender<Event>>,
}

impl Outgoing {
    pub fn speed(&self) -> f64 {
        let secs = self.started.elapsed().as_secs_f64();
        if secs < 0.3 { 0.0 } else { self.done as f64 / secs }
    }
}

/// What the window reads.
#[derive(Default)]
pub struct Shared {
    pub nearby: Mutex<Vec<NearbyDevice>>,
    /// Devices nearby whose Quick Share is set to Contacts or Your devices. They hide
    /// their names, so they can't be listed; this is only to say they are there.
    pub hidden: Mutex<HashSet<String>>,
    pub requests: Mutex<Vec<Request>>,
    pub sends: Mutex<Vec<Outgoing>>,
    /// Short messages for the window to show once.
    pub notices: Mutex<Vec<String>>,
    /// Why Quick Share isn't running, if it isn't.
    pub error: Mutex<Option<String>>,
}

struct QrSession {
    key: Arc<QrKey>,
    files: Vec<PathBuf>,
}

pub(crate) struct Inner {
    app: Arc<State>,
    ui: Shared,
    endpoint_id: [u8; 4],
    name: String,
    qr: Mutex<Option<QrSession>>,
    mdns: Mutex<Option<ServiceDaemon>>,
}

impl Inner {
    fn repaint(&self) {
        self.app.repaint();
    }

    fn notify(&self, message: impl Into<String>) {
        lock(&self.ui.notices).push(message.into());
        self.repaint();
    }

    fn update_send(&self, id: u64, change: impl FnOnce(&mut Outgoing)) {
        if let Some(send) = lock(&self.ui.sends).iter_mut().find(|s| s.id == id) {
            change(send);
        }
        self.repaint();
    }

    /// Starts sending `files` to `device` on a new thread.
    fn start_send(self: &Arc<Self>, device: NearbyDevice, files: Vec<PathBuf>, qr: Option<Arc<QrKey>>) {
        if files.is_empty() {
            return;
        }
        let id = self.app.next_id();
        let cancelled = Arc::new(AtomicBool::new(false));
        lock(&self.ui.sends).push(Outgoing {
            id,
            to: device.name.clone(),
            kind: device.kind,
            files: files
                .iter()
                .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                .collect(),
            state: SendState::Connecting,
            done: 0,
            total: 0,
            started: Instant::now(),
            cancelled: cancelled.clone(),
            wake: None,
        });
        self.repaint();
        let inner = self.clone();
        thread::spawn(move || outbound::run(&inner, id, device, files, qr, cancelled));
    }
}

/// The running Quick Share service.
pub struct QuickShare {
    inner: Arc<Inner>,
}

impl QuickShare {
    /// Starts listening and announcing. Problems are reported in [`Shared::error`].
    pub fn start(app: Arc<State>) -> Self {
        let inner = Self::new_inner(app);
        let started = Self::listen(&inner).and_then(|port| discovery::start(&inner, port));
        match started {
            Ok(daemon) => *lock(&inner.mdns) = Some(daemon),
            Err(e) => *lock(&inner.ui.error) = Some(format!("Quick Share could not start: {e:#}")),
        }
        Self { inner }
    }

    fn new_inner(app: Arc<State>) -> Arc<Inner> {
        Arc::new(Inner {
            name: app.mac_name.clone(),
            app,
            ui: Shared::default(),
            endpoint_id: wire::new_endpoint_id(),
            qr: Mutex::new(None),
            mdns: Mutex::new(None),
        })
    }

    /// Accepts incoming connections; returns the port.
    fn listen(inner: &Arc<Inner>) -> anyhow::Result<u16> {
        // "::" takes IPv6 and IPv4 on macOS, since mDNS announces both kinds of address.
        let listener = TcpListener::bind(("::", 0)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        let port = listener.local_addr()?.port();
        let accept_inner = inner.clone();
        thread::Builder::new().name("quickshare-accept".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let inner = accept_inner.clone();
                thread::spawn(move || inbound::handle(&inner, stream));
            }
        })?;
        Ok(port)
    }

    pub fn ui(&self) -> &Shared {
        &self.inner.ui
    }

    /// Sends files to a device from the nearby list.
    pub fn send_to(&self, device_id: &str, files: Vec<PathBuf>) {
        let device = lock(&self.inner.ui.nearby).iter().find(|d| d.id == device_id).cloned();
        if let Some(device) = device {
            self.inner.start_send(device, files, None);
        }
    }

    /// The Quick Share QR code link for sending `files`. The first phone that scans
    /// it gets them. Calling again keeps the same code and updates the files.
    pub fn qr_link(&self, files: Vec<PathBuf>) -> String {
        let mut qr = lock(&self.inner.qr);
        let session = qr.get_or_insert_with(|| QrSession { key: Arc::new(QrKey::generate()), files: Vec::new() });
        session.files = files;
        session.key.url.clone()
    }

    pub fn clear_qr(&self) {
        *lock(&self.inner.qr) = None;
    }

    /// Accept or decline an incoming request.
    pub fn respond(&self, request_id: u64, accept: bool) {
        let mut requests = lock(&self.inner.ui.requests);
        if let Some(pos) = requests.iter().position(|r| r.id == request_id) {
            let request = requests.remove(pos);
            let _ = request.respond.send(Event::Decision(accept));
        }
        drop(requests);
        self.inner.repaint();
    }

    pub fn cancel_send(&self, id: u64) {
        if let Some(send) = lock(&self.inner.ui.sends).iter().find(|s| s.id == id) {
            send.cancelled.store(true, Ordering::Relaxed);
            if let Some(wake) = &send.wake {
                let _ = wake.send(Event::Cancel);
            }
        }
    }

    /// Removes finished sends from the list.
    pub fn clear_finished(&self) {
        lock(&self.inner.ui.sends).retain(|s| !s.state.finished());
    }

    /// Removes one finished send from the list.
    pub fn dismiss_send(&self, id: u64) {
        lock(&self.inner.ui.sends).retain(|s| s.id != id || !s.state.finished());
    }

    /// Made-up phones and transfers with no networking, for screenshots.
    /// `with_request` also shows an incoming request.
    pub fn demo(app: Arc<State>, with_request: bool) -> Self {
        use std::time::Duration;
        let inner = Self::new_inner(app);
        let ui = &inner.ui;
        let device = |id: &str, name: &str, kind, via_qr| NearbyDevice {
            id: id.into(),
            name: name.into(),
            kind,
            addrs: Vec::new(),
            via_qr,
        };
        *lock(&ui.nearby) = vec![
            device("demo-1", "Galaxy S24", DeviceKind::Phone, false),
            device("demo-2", "Pixel 9 Pro", DeviceKind::Phone, true),
            device("demo-3", "Galaxy Tab S9", DeviceKind::Tablet, false),
        ];
        lock(&ui.hidden).extend(["h1", "h2", "h3", "h4"].map(String::from));
        let send = |id, to: &str, kind, file: &str, state, done, total, secs_ago| Outgoing {
            id,
            to: to.into(),
            kind,
            files: vec![file.into()],
            state,
            done,
            total,
            started: Instant::now() - Duration::from_secs(secs_ago),
            cancelled: Arc::default(),
            wake: None,
        };
        *lock(&ui.sends) = vec![
            send(1, "Pixel 9 Pro", DeviceKind::Phone, "Slides.pdf", SendState::Done, 8_400_000, 8_400_000, 40),
            send(2, "Galaxy S24", DeviceKind::Phone, "Concert.mov", SendState::Sending, 46_000_000, 72_000_000, 1),
        ];
        if with_request {
            // A moment after start, like a real request.
            let later = inner.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(800));
                let (respond, _) = std::sync::mpsc::channel();
                lock(&later.ui.requests).push(Request {
                    id: 1,
                    from: "Pixel 9 Pro".into(),
                    kind: DeviceKind::Phone,
                    pin: "4821".into(),
                    files: vec![("IMG_2041.jpg".into(), 3_412_000), ("Boarding pass.pdf".into(), 182_000)],
                    texts: Vec::new(),
                    respond,
                });
                later.repaint();
            });
        }
        Self { inner }
    }
}

impl Drop for QuickShare {
    fn drop(&mut self) {
        if let Some(daemon) = lock(&self.inner.mdns).take() {
            let _ = daemon.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nearwave-qs-{tag}-{}", crypto::random_i64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Two instances in one process, without mDNS: `b` listens, `a` sends to it.
    fn pair(tag: &str) -> (QuickShare, QuickShare, u16, PathBuf) {
        let dir = temp_dir(tag);
        let a = QuickShare { inner: QuickShare::new_inner(Arc::new(State::new(dir.join("a")))) };
        let b = QuickShare { inner: QuickShare::new_inner(Arc::new(State::new(dir.join("b")))) };
        let port = QuickShare::listen(&b.inner).unwrap();
        (a, b, port, dir)
    }

    fn device(port: u16) -> NearbyDevice {
        NearbyDevice {
            id: "test".into(),
            name: "Test phone".into(),
            kind: DeviceKind::Phone,
            addrs: vec![SocketAddr::from(([127, 0, 0, 1], port))],
            via_qr: false,
        }
    }

    fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
        for _ in 0..300 {
            if let Some(v) = f() {
                return v;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }

    fn send_state(qs: &QuickShare) -> SendState {
        lock(&qs.inner.ui.sends).last().map(|s| s.state.clone()).unwrap()
    }

    #[test]
    fn sends_files_after_accept() {
        let (a, b, port, dir) = pair("accept");
        let big: Vec<u8> = (0..1_300_000u32).map(|i| (i * 7 % 256) as u8).collect();
        std::fs::write(dir.join("photo.jpg"), &big).unwrap();
        std::fs::write(dir.join("empty.txt"), b"").unwrap();
        std::fs::write(dir.join("नोट्स.md"), "hello").unwrap();
        let files = vec![dir.join("photo.jpg"), dir.join("empty.txt"), dir.join("नोट्स.md")];

        a.inner.start_send(device(port), files, Some(Arc::new(QrKey::generate())));

        let (request_id, pin, names) = wait_for("the request", || {
            lock(&b.inner.ui.requests).first().map(|r| (r.id, r.pin.clone(), r.files.clone()))
        });
        assert_eq!(names, vec![("photo.jpg".into(), big.len() as u64), ("empty.txt".into(), 0), ("नोट्स.md".into(), 5)]);
        assert_eq!(lock(&b.inner.ui.requests)[0].from, a.inner.name);
        // Both screens show the same PIN.
        assert_eq!(send_state(&a), SendState::Waiting(pin));

        b.respond(request_id, true);
        wait_for("the send to finish", || send_state(&a).finished().then_some(()));
        assert_eq!(send_state(&a), SendState::Done);

        let inbox = wait_for("all files", || {
            let inbox = lock(&b.inner.app.inbox);
            (inbox.len() == 3).then(|| inbox.iter().map(|f| f.path.clone()).collect::<Vec<_>>())
        });
        let saved = dir.join("b");
        assert_eq!(std::fs::read(saved.join("photo.jpg")).unwrap(), big);
        assert_eq!(std::fs::read(saved.join("empty.txt")).unwrap(), b"");
        assert_eq!(std::fs::read_to_string(saved.join("नोट्स.md")).unwrap(), "hello");
        assert!(inbox.iter().all(|p| p.starts_with(&saved)));
        let leftovers: Vec<_> = std::fs::read_dir(&saved)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
        assert!(lock(&b.inner.app.transfers).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn decline_is_reported() {
        let (a, b, port, dir) = pair("decline");
        std::fs::write(dir.join("x.bin"), b"data").unwrap();
        a.inner.start_send(device(port), vec![dir.join("x.bin")], None);
        let id = wait_for("the request", || lock(&b.inner.ui.requests).first().map(|r| r.id));
        b.respond(id, false);
        wait_for("the send to end", || send_state(&a).finished().then_some(()));
        assert_eq!(send_state(&a), SendState::Declined);
        assert!(lock(&b.inner.app.inbox).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sender_can_cancel_while_waiting() {
        let (a, b, port, dir) = pair("cancel");
        std::fs::write(dir.join("x.bin"), b"data").unwrap();
        a.inner.start_send(device(port), vec![dir.join("x.bin")], None);
        wait_for("the request", || lock(&b.inner.ui.requests).first().map(|r| r.id));
        let send_id = lock(&a.inner.ui.sends)[0].id;
        a.cancel_send(send_id);
        wait_for("the send to end", || send_state(&a).finished().then_some(()));
        assert_eq!(send_state(&a), SendState::Cancelled);
        // The receiver drops the request when the sender goes away.
        wait_for("the request to go away", || lock(&b.inner.ui.requests).is_empty().then_some(()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unreachable_device_fails_cleanly() {
        let (a, _b, _port, dir) = pair("unreachable");
        std::fs::write(dir.join("x.bin"), b"data").unwrap();
        let mut d = device(1);
        d.addrs = vec![SocketAddr::from(([127, 0, 0, 1], 1))];
        a.inner.start_send(d, vec![dir.join("x.bin")], None);
        wait_for("the send to end", || send_state(&a).finished().then_some(()));
        assert!(matches!(send_state(&a), SendState::Failed(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Plays a phone sending two files to a running copy of the app, to try its dialog:
    /// `NEARWAVE_TARGET=127.0.0.1:<port> cargo test live_app -- --ignored --nocapture`.
    /// The port is in `dns-sd -L <instance> _FC9F5ED42C8A._tcp`. It waits
    /// `NEARWAVE_WAIT` seconds (default 30) for an answer, then cancels.
    #[test]
    #[ignore]
    fn live_app() {
        let target: SocketAddr = std::env::var("NEARWAVE_TARGET").expect("NEARWAVE_TARGET").parse().unwrap();
        let wait: u64 = std::env::var("NEARWAVE_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(30);
        let dir = temp_dir("live");
        let photo: Vec<u8> = (0..3_500_000u32).map(|i| (i * 13 % 251) as u8).collect();
        std::fs::write(dir.join("IMG_2041.jpg"), &photo).unwrap();
        std::fs::write(dir.join("Boarding pass.pdf"), vec![7u8; 180_000]).unwrap();
        let phone = QuickShare {
            inner: Arc::new(Inner {
                app: Arc::new(State::new(dir.join("in"))),
                ui: Shared::default(),
                endpoint_id: wire::new_endpoint_id(),
                name: "Galaxy S26 (test)".into(),
                qr: Mutex::new(None),
                mdns: Mutex::new(None),
            }),
        };
        let mut mac = device(target.port());
        mac.addrs = vec![target];
        phone.inner.start_send(mac, vec![dir.join("IMG_2041.jpg"), dir.join("Boarding pass.pdf")], None);
        let pin = wait_for("the PIN", || match send_state(&phone) {
            SendState::Waiting(pin) => Some(pin),
            s if s.finished() => panic!("ended early: {s:?}"),
            _ => None,
        });
        println!("PIN {pin}: answer in the app within {wait} s");
        for _ in 0..wait * 10 {
            if send_state(&phone).finished() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        if !send_state(&phone).finished() {
            let id = lock(&phone.inner.ui.sends)[0].id;
            phone.cancel_send(id);
            wait_for("the cancel", || send_state(&phone).finished().then_some(()));
        }
        println!("result: {:?}", send_state(&phone));
        let _ = std::fs::remove_dir_all(dir);
    }
}
