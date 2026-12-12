//! Nearwave: Quick Share between a Mac and Android phones, with nothing to install on the phone.
//!
//! * Phone to Mac: the Mac shows up in the phone's Quick Share sheet.
//! * Mac to phone: pick a nearby phone, or let the phone scan a Quick Share QR code.
//! * Any other phone (an iPhone, say) can use a web page instead: see `server.rs`.
//!
//! Files given on the command line go into the Send tray. If the app is already open,
//! they are handed to it instead (`--forward` only tries that, for Finder's Quick Action).

mod handoff;
mod quick_action;
mod quickshare;
mod server;
mod theme;
mod widgets;

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Label, Layout, Margin, Rect, RichText, Sense, Stroke,
    UiBuilder, Vec2, ViewportCommand, pos2, vec2,
};
use quickshare::{DeviceKind, NearbyDevice, QuickShare, SendState};
use server::{Direction, State, lock};
use theme::{Palette, bold, regular};
use widgets::{Icon, Kind, button, icon_button};

/// The app's name, shown in the window and on the phone page. Change it here only.
pub const APP_NAME: &str = "Nearwave";

const SIDEBAR_WIDTH: f32 = 330.0;
/// Space kept free at the top for the macOS window buttons.
const TITLEBAR: f32 = 40.0;

fn main() -> eframe::Result {
    // NEARWAVE_DEMO=1 (or =request) shows made-up phones and files, for screenshots.
    let demo = std::env::var("NEARWAVE_DEMO").ok();
    let (handoff, files) = if demo.is_some() {
        (None, Vec::new())
    } else {
        let mut args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();
        let forward_only = args.first().is_some_and(|a| a == "--forward");
        if forward_only {
            args.remove(0);
        }
        let files: Vec<PathBuf> = args.iter().filter_map(|a| std::path::absolute(a).ok()).collect();
        if handoff::forward(&files) {
            return Ok(());
        }
        if forward_only {
            std::process::exit(1);
        }
        quick_action::ensure();
        (handoff::listen(), files)
    };

    // Without this, eframe puts its own icon in the Dock while the app runs.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-512.png")).ok();
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title(APP_NAME)
            .with_inner_size([1000.0, 760.0])
            .with_min_inner_size([860.0, 680.0])
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new(cc.egui_ctx.clone(), handoff, files, demo)))
        }),
    )
}

/// A network address of the Mac that a browser on the phone could reach.
struct Network {
    interface: String,
    ip: IpAddr,
}

/// A phone using the web page.
struct BrowserDevice {
    kind: String,
    ip: IpAddr,
    online: bool,
    seen_secs: u64,
}

struct App {
    state: Arc<State>,
    quick_share: QuickShare,
    web_port: Result<u16, String>,
    networks: Vec<Network>,
    chosen_ip: Option<IpAddr>,
    last_network_scan: Instant,
    qr_cache: Vec<(String, egui::TextureHandle)>,
    notice: Option<(String, Instant)>,
    show_browser: bool,
    announced_requests: HashSet<u64>,
    handoff: Option<Arc<handoff::Handoff>>,
}

impl App {
    fn new(
        ctx: egui::Context,
        handoff: Option<Arc<handoff::Handoff>>,
        files: Vec<PathBuf>,
        demo: Option<String>,
    ) -> Self {
        let save_dir = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(|| PathBuf::from("."));
        let mut state = State::new(save_dir);
        if demo.is_some() {
            state.mac_name = "MacBook Air".into();
        }
        let state = Arc::new(state);
        state.set_ctx(ctx.clone());
        if let Some(h) = &handoff {
            h.set_ctx(ctx);
        }
        let (web_port, quick_share) = match &demo {
            Some(mode) => {
                fill_demo(&state);
                (Err("demo mode".to_string()), QuickShare::demo(state.clone(), mode == "request"))
            }
            None => (server::start(state.clone()), QuickShare::start(state.clone())),
        };
        let networks = find_networks();
        let chosen_ip = default_ip(&networks);
        let mut app = Self {
            state,
            quick_share,
            web_port,
            networks,
            chosen_ip,
            last_network_scan: Instant::now(),
            qr_cache: Vec::new(),
            notice: None,
            show_browser: false,
            announced_requests: HashSet::new(),
            handoff,
        };
        app.add_files(files);
        app
    }

    /// Picks up files from Finder's Quick Action or a second launch.
    fn take_handoff(&mut self, ctx: &egui::Context) {
        let Some(handoff) = &self.handoff else { return };
        let (paths, show) = handoff.take();
        if show {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if !paths.is_empty() {
            self.add_files(paths);
        }
    }

    fn web_link(&self) -> Option<String> {
        let port = *self.web_port.as_ref().ok()?;
        let ip = self.chosen_ip?;
        Some(format!("http://{ip}:{port}/?k={}", self.state.key()))
    }

    /// Wi-Fi can change while the app is open, so look for addresses again now and then.
    fn rescan_networks(&mut self) {
        if self.last_network_scan.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.last_network_scan = Instant::now();
        self.networks = find_networks();
        if !self.networks.iter().any(|n| Some(n.ip) == self.chosen_ip) {
            self.chosen_ip = default_ip(&self.networks);
        }
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), Instant::now()));
    }

    /// A QR code texture for `text`, kept for a while so it isn't remade every frame.
    fn qr(&mut self, ctx: &egui::Context, text: &str) -> Option<egui::TextureHandle> {
        if let Some((_, t)) = self.qr_cache.iter().find(|(k, _)| k == text) {
            return Some(t.clone());
        }
        let texture = qr_texture(ctx, text)?;
        self.qr_cache.push((text.to_owned(), texture.clone()));
        if self.qr_cache.len() > 4 {
            drop(self.qr_cache.remove(0));
        }
        Some(texture)
    }

    /// The files waiting to be sent.
    fn tray(&self) -> Vec<PathBuf> {
        lock(&self.state.outbox).iter().map(|f| f.path.clone()).collect()
    }

    fn browser_devices(&self) -> Vec<BrowserDevice> {
        let mut list: Vec<BrowserDevice> = lock(&self.state.devices)
            .iter()
            .map(|(ip, d)| BrowserDevice {
                kind: d.kind.clone(),
                ip: *ip,
                online: d.last_seen.elapsed() < Duration::from_secs(6),
                seen_secs: d.last_seen.elapsed().as_secs(),
            })
            .collect();
        list.sort_by_key(|d| (!d.online, d.seen_secs));
        list
    }

    fn take_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.add_files(dropped);
        }
    }

    fn pick_files(&mut self) {
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            self.add_files(paths);
        }
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let count = paths.len();
        let skipped = self.state.share_paths(paths);
        if skipped > 0 {
            self.notify(format!("Skipped {skipped} folder(s). Zip a folder first to send it."));
        } else if count > 0 {
            let s = if count == 1 { "" } else { "s" };
            self.notify(format!("{count} file{s} ready. Pick a phone to send to."));
        }
    }

    fn send_to(&mut self, device: &NearbyDevice) {
        let files = self.tray();
        if files.is_empty() {
            self.notify("Add files first, then pick a phone.");
            return;
        }
        self.quick_share.send_to(&device.id, files);
    }

    /// Shows messages from Quick Share, and brings the window forward for new requests.
    fn poll_quick_share(&mut self, ctx: &egui::Context) {
        let last = lock(&self.quick_share.ui().notices).drain(..).last();
        if let Some(message) = last {
            self.notify(message);
        }
        let ids: Vec<u64> = lock(&self.quick_share.ui().requests).iter().map(|r| r.id).collect();
        for id in ids {
            if self.announced_requests.insert(id) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
        }
    }

    // -----------------------------------------------------------------------
    // Sidebar: this Mac, how to send from the phone, nearby phones

    fn sidebar(&mut self, ui: &mut egui::Ui, p: Palette, animate: bool, time: f64) {
        ui.add_space(TITLEBAR + 4.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
            paint_logo(ui.painter(), r, p);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(APP_NAME).font(bold(15.5)).color(p.text));
                ui.label(RichText::new("Quick Share for Mac").font(regular(11.5)).color(p.muted));
            });
        });

        let error = lock(&self.quick_share.ui().error).clone();
        let (color, status) = match &error {
            Some(_) => (p.bad, "Quick Share is off"),
            None => (p.accent, "Visible to nearby phones"),
        };
        widgets::radar_hero(ui, p, Icon::Laptop, color, animate && error.is_none(), time);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(&self.state.mac_name).font(bold(17.0)).color(p.text));
            status_line(ui, status, color, error.is_none(), time);
        });
        if let Some(e) = error {
            ui.add_space(4.0);
            ui.label(RichText::new(e).font(regular(11.5)).color(p.bad));
        }

        ui.add_space(16.0);
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(RichText::new("Send from your phone").font(bold(13.0)).color(p.text));
                ui.label(
                    RichText::new(format!("Tap Share, then Quick Share, then pick {}.", self.state.mac_name))
                        .font(regular(12.5))
                        .color(p.muted),
                );
            });

        ui.add_space(18.0);
        widgets::overline(ui, p, "Nearby");
        ui.add_space(2.0);
        let nearby = lock(&self.quick_share.ui().nearby).clone();
        let hidden = lock(&self.quick_share.ui().hidden).len();
        let browsers = self.browser_devices();
        let has_files = !lock(&self.state.outbox).is_empty();
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .max_height((ui.available_height() - 76.0).max(60.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if nearby.is_empty() && browsers.is_empty() && hidden == 0 {
                    let text = "No phones in sight yet. A phone appears here while its Quick Share screen is open.";
                    ui.label(RichText::new(text).font(regular(12.5)).color(p.muted));
                }
                for d in &nearby {
                    let subtitle = if d.via_qr { "Scanned your code" } else { "Quick Share" };
                    let tip = if has_files { "Send the files to this phone" } else { "Add files to send" };
                    let row = device_row(ui, p, device_icon(d.kind), &d.name, subtitle, Some(p.ok), time, true);
                    if row.on_hover_text(tip).clicked() {
                        chosen = Some(d.clone());
                    }
                }
                for b in &browsers {
                    let subtitle = if b.online {
                        format!("Browser · {} · connected", b.ip)
                    } else {
                        format!("Browser · seen {}", ago(b.seen_secs))
                    };
                    device_row(ui, p, Icon::Globe, &b.kind, &subtitle, b.online.then_some(p.ok), time, false);
                }
                if hidden > 0 {
                    ui.add_space(6.0);
                    hidden_hint(ui, p, hidden, nearby.is_empty() && browsers.is_empty());
                }
            });
        if let Some(d) = chosen {
            self.send_to(&d);
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.label(RichText::new("For iPhones and phones without Quick Share").font(regular(11.5)).color(p.faint));
            let w = ui.available_width();
            if button(ui, p, Kind::Secondary, Some(Icon::Globe), "Connect with a browser", Some(w)).clicked() {
                self.show_browser = true;
            }
        });
    }

    // -----------------------------------------------------------------------
    // Main area: files to send, where to send them, activity, received

    fn main_area(&mut self, ui: &mut egui::Ui, p: Palette, dark: bool, time: f64) {
        ui.add_space(TITLEBAR + 6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            let tray = self.tray();
            let mut pick = false;
            let mut clear = false;
            section_header(ui, p, "Send", "Add files, then pick a phone.", |ui| {
                pick = button(ui, p, Kind::Primary, Some(Icon::Plus), "Add files", None).clicked();
                if !tray.is_empty() {
                    clear = button(ui, p, Kind::Secondary, None, "Clear", None).clicked();
                }
            });
            if pick {
                self.pick_files();
            }
            if clear {
                lock(&self.state.outbox).clear();
            }
            ui.add_space(12.0);
            self.tray_card(ui, p, dark);

            if tray.is_empty() {
                self.quick_share.clear_qr();
            } else {
                ui.add_space(14.0);
                self.send_to_card(ui, p, &tray, time);
            }

            if !lock(&self.quick_share.ui().sends).is_empty() {
                ui.add_space(26.0);
                let mut clear_done = false;
                section_header(ui, p, "Activity", "Files you are sending with Quick Share.", |ui| {
                    clear_done = button(ui, p, Kind::Secondary, None, "Clear finished", None).clicked();
                });
                if clear_done {
                    self.quick_share.clear_finished();
                }
                ui.add_space(12.0);
                self.activity_card(ui, p);
            }

            ui.add_space(28.0);
            let save_dir = self.state.save_dir();
            let mut open = false;
            let mut change = false;
            let subtitle = format!("Saved to {}", pretty_path(&save_dir));
            section_header(ui, p, "Received", &subtitle, |ui| {
                change = button(ui, p, Kind::Secondary, None, "Change…", None).clicked();
                open = button(ui, p, Kind::Secondary, Some(Icon::Folder), "Open folder", None).clicked();
            });
            if open {
                let _ = std::process::Command::new("open").arg(&save_dir).spawn();
            }
            if change {
                if let Some(dir) = rfd::FileDialog::new().set_directory(&save_dir).pick_folder() {
                    self.state.set_save_dir(dir);
                }
            }
            ui.add_space(12.0);
            self.received_card(ui, p, dark);
            ui.add_space(12.0);
        });
    }

    fn tray_card(&mut self, ui: &mut egui::Ui, p: Palette, dark: bool) {
        let files: Vec<(u64, String, u64, u32)> = lock(&self.state.outbox)
            .iter()
            .map(|f| (f.id, f.name.clone(), f.size, f.downloads))
            .collect();
        if files.is_empty() {
            if drop_zone(ui, p).clicked() {
                self.pick_files();
            }
            return;
        }
        let browser_sending: Vec<(u64, f32)> = lock(&self.state.transfers)
            .values()
            .filter(|t| t.direction == Direction::ToPhone)
            .filter_map(|t| Some((t.file_id?, t.fraction())))
            .collect();

        let mut remove = None;
        widgets::card(ui, p, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (id, name, size, downloads) in &files {
                let progress = browser_sending.iter().find(|s| s.0 == *id).map(|s| s.1);
                let (meta, color) = if progress.is_some() {
                    (format!("{} · downloading in a browser", human_size(*size)), p.accent)
                } else if *downloads > 0 {
                    (format!("{} · downloaded in a browser", human_size(*size)), p.ok)
                } else {
                    (human_size(*size), p.muted)
                };
                item_row(ui, p, dark, Leading::File(name), name, &meta, color, progress, |ui| {
                    if icon_button(ui, p, Icon::Close, "Remove").clicked() {
                        remove = Some(*id);
                    }
                });
            }
        });
        if let Some(id) = remove {
            lock(&self.state.outbox).retain(|f| f.id != id);
        }
    }

    /// Nearby phones to send to, and a Quick Share QR code for phones that aren't listed.
    fn send_to_card(&mut self, ui: &mut egui::Ui, p: Palette, tray: &[PathBuf], time: f64) {
        let nearby = lock(&self.quick_share.ui().nearby).clone();
        let link = self.quick_share.qr_link(tray.to_vec());
        let texture = self.qr(ui.ctx(), &link);
        let mut chosen = None;
        egui::Frame::new()
            .fill(p.surface)
            .corner_radius(CornerRadius::same(18))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let qr_width = 160.0;
                    let gap = 24.0 + 2.0 * ui.spacing().item_spacing.x;
                    let left = ui.available_width() - qr_width - gap;
                    ui.allocate_ui_with_layout(vec2(left, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(left);
                        widgets::overline(ui, p, "Send to");
                        ui.add_space(6.0);
                        if nearby.is_empty() {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                widgets::status_dot(ui.painter(), r.center(), p.accent, true, time);
                                ui.label(RichText::new("Looking for phones…").font(bold(14.0)).color(p.text));
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                for d in &nearby {
                                    if device_bubble(ui, p, d).clicked() {
                                        chosen = Some(d.clone());
                                    }
                                }
                            });
                        }
                    });
                    ui.add_space(24.0);
                    ui.allocate_ui_with_layout(vec2(qr_width, 0.0), Layout::top_down(Align::Center), |ui| {
                        if let Some(t) = &texture {
                            widgets::qr_tile(ui, t, 140.0)
                                .on_hover_text("A Quick Share code. The phone that scans it gets the files.");
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Phone not listed?\nScan with its camera.")
                                .font(regular(11.5))
                                .color(p.muted),
                        );
                    });
                });
            });
        if let Some(device) = chosen {
            self.send_to(&device);
        }
    }

    fn activity_card(&mut self, ui: &mut egui::Ui, p: Palette) {
        struct Row {
            id: u64,
            title: String,
            kind: DeviceKind,
            state: SendState,
            done: u64,
            total: u64,
            speed: f64,
        }
        let rows: Vec<Row> = lock(&self.quick_share.ui().sends)
            .iter()
            .rev()
            .map(|s| Row {
                id: s.id,
                title: match s.files.as_slice() {
                    [one] => format!("{one} to {}", s.to),
                    many => format!("{} files to {}", many.len(), s.to),
                },
                kind: s.kind,
                state: s.state.clone(),
                done: s.done,
                total: s.total,
                speed: s.speed(),
            })
            .collect();
        let mut cancel = None;
        let mut dismiss = None;
        widgets::card(ui, p, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for r in &rows {
                let fraction = if r.total == 0 { 0.0 } else { r.done as f32 / r.total as f32 };
                let (meta, color, progress) = match &r.state {
                    SendState::Connecting => ("Connecting…".to_string(), p.muted, None),
                    SendState::Waiting(pin) => (format!("PIN {pin} · accept on the phone"), p.accent, None),
                    SendState::Sending => (
                        format!("{} of {}{}", human_size(r.done), human_size(r.total), speed_text(r.speed)),
                        p.accent,
                        Some(fraction),
                    ),
                    SendState::Done => (format!("Sent · {}", human_size(r.total)), p.ok, None),
                    SendState::Declined => ("Declined on the phone".to_string(), p.bad, None),
                    SendState::Failed(why) => (format!("Not sent: {why}"), p.bad, None),
                    SendState::Cancelled => ("Cancelled".to_string(), p.muted, None),
                };
                let finished = r.state.finished();
                let leading = Leading::Round(device_icon(r.kind));
                item_row(ui, p, false, leading, &r.title, &meta, color, progress, |ui| {
                    let tip = if finished { "Remove from the list" } else { "Cancel" };
                    if icon_button(ui, p, Icon::Close, tip).clicked() {
                        if finished {
                            dismiss = Some(r.id);
                        } else {
                            cancel = Some(r.id);
                        }
                    }
                });
            }
        });
        if let Some(id) = cancel {
            self.quick_share.cancel_send(id);
        }
        if let Some(id) = dismiss {
            self.quick_share.dismiss_send(id);
        }
    }

    fn received_card(&mut self, ui: &mut egui::Ui, p: Palette, dark: bool) {
        let incoming: Vec<(String, f32, u64, u64, f64)> = lock(&self.state.transfers)
            .values()
            .filter(|t| t.direction == Direction::ToMac)
            .map(|t| (t.name.clone(), t.fraction(), t.done, t.total, t.speed()))
            .collect();
        let received: Vec<(String, PathBuf, u64, String, u64, Option<String>)> = lock(&self.state.inbox)
            .iter()
            .rev()
            .map(|f| {
                let secs = f.at.elapsed().unwrap_or_default().as_secs();
                (f.name.clone(), f.path.clone(), f.size, f.from.clone(), secs, f.text.clone())
            })
            .collect();

        let mut copied = false;
        widgets::card(ui, p, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if incoming.is_empty() && received.is_empty() {
                let hint = "On your phone: Share, then Quick Share, then this Mac.";
                empty_state(ui, p, Icon::Down, "Nothing received yet", hint);
                return;
            }
            for (name, fraction, done, total, speed) in &incoming {
                let meta =
                    format!("Receiving · {} of {}{}", human_size(*done), human_size(*total), speed_text(*speed));
                item_row(ui, p, dark, Leading::File(name), name, &meta, p.accent, Some(*fraction), |_| {});
            }
            for (name, path, size, from, secs, text) in &received {
                if let Some(text) = text {
                    let preview: String = text.chars().take(90).collect::<String>().replace('\n', " ");
                    let meta = format!("from {from} · {}", ago(*secs));
                    let is_link = text.starts_with("http://") || text.starts_with("https://");
                    let title = if preview.is_empty() { name.as_str() } else { preview.as_str() };
                    item_row(ui, p, dark, Leading::Round(Icon::Text), title, &meta, p.muted, None, |ui| {
                        if is_link && icon_button(ui, p, Icon::Open, "Open link").clicked() {
                            let _ = std::process::Command::new("open").arg(text).spawn();
                        }
                        if icon_button(ui, p, Icon::Copy, "Copy").clicked() {
                            ui.ctx().copy_text(text.clone());
                            copied = true;
                        }
                    });
                } else {
                    let meta = format!("{} · from {} · {}", human_size(*size), from, ago(*secs));
                    item_row(ui, p, dark, Leading::File(name), name, &meta, p.muted, None, |ui| {
                        if icon_button(ui, p, Icon::Open, "Open").clicked() {
                            let _ = std::process::Command::new("open").arg(path).spawn();
                        }
                        if icon_button(ui, p, Icon::Search, "Show in Finder").clicked() {
                            let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
                        }
                    });
                }
            }
        });
        if copied {
            self.notify("Copied");
        }
    }

    // -----------------------------------------------------------------------
    // Dialogs

    /// "Galaxy S26 wants to share 3 files", with the PIN, Decline and Accept.
    fn request_dialog(&mut self, ctx: &egui::Context, p: Palette, dark: bool) {
        let request = lock(&self.quick_share.ui().requests)
            .first()
            .map(|r| (r.id, r.from.clone(), r.kind, r.pin.clone(), r.files.clone(), r.texts.clone()));
        let Some((id, from, kind, pin, files, texts)) = request else { return };

        let mut answer = None;
        egui::Modal::new(egui::Id::unique("nearwave-request"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(dialog_frame(p))
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 32.0, p.accent_soft);
                    let icon_rect = Rect::from_center_size(r.center(), Vec2::splat(30.0));
                    widgets::paint_icon(ui.painter(), icon_rect, device_icon(kind), p.accent);
                    ui.add_space(6.0);
                    ui.label(RichText::new(&from).font(bold(19.0)).color(p.text));
                    let what = match (files.len(), texts.len()) {
                        (0, 1) => "some text".to_string(),
                        (1, 0) => "a file".to_string(),
                        (f, 0) => format!("{f} files"),
                        (f, t) => format!("{} items", f + t),
                    };
                    ui.label(RichText::new(format!("wants to share {what}")).font(regular(13.5)).color(p.muted));
                });
                ui.add_space(12.0);

                ui.spacing_mut().item_spacing.y = 2.0;
                for (name, size) in files.iter().take(4) {
                    compact_row(ui, p, dark, Leading::File(name), name, &human_size(*size));
                }
                if files.len() > 4 {
                    let more = format!("and {} more", files.len() - 4);
                    ui.label(RichText::new(more).font(regular(12.5)).color(p.muted));
                }
                for title in texts.iter().take(2) {
                    compact_row(ui, p, dark, Leading::Round(Icon::Text), title, "Text");
                }

                ui.add_space(14.0);
                egui::Frame::new()
                    .fill(p.raised)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                widgets::overline(ui, p, "PIN");
                                let hint = "Check it matches the phone";
                                ui.label(RichText::new(hint).font(regular(12.0)).color(p.muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let digits = RichText::new(&pin).font(bold(26.0)).color(p.text);
                                ui.label(digits.extra_letter_spacing(5.0));
                            });
                        });
                    });

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if button(ui, p, Kind::Secondary, None, "Decline", Some(w)).clicked() {
                        answer = Some(false);
                    }
                    if button(ui, p, Kind::Primary, Some(Icon::Check), "Accept", Some(w)).clicked() {
                        answer = Some(true);
                    }
                });
            });
        if let Some(accept) = answer {
            self.quick_share.respond(id, accept);
        }
    }

    /// The web page fallback: a QR code that opens a page in any phone's browser.
    fn browser_dialog(&mut self, ctx: &egui::Context, p: Palette) {
        let link = self.web_link();
        let texture = link.as_ref().and_then(|l| self.qr(ctx, l));
        let mut close = false;
        let mut copied = false;
        let modal = egui::Modal::new(egui::Id::unique("nearwave-browser"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(dialog_frame(p))
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Connect with a browser").font(bold(19.0)).color(p.text));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "For iPhones and phones without Quick Share. Scan with the camera \
                             to open a page for sending and receiving files.",
                        )
                        .font(regular(12.5))
                        .color(p.muted),
                    );
                    ui.add_space(14.0);
                    match (&self.web_port, &texture) {
                        (Err(e), _) => {
                            let text = format!("The web page could not start: {e}");
                            ui.label(RichText::new(text).color(p.bad));
                        }
                        (_, None) => {
                            ui.label(RichText::new("No Wi-Fi. Join a network first.").color(p.bad));
                        }
                        (Ok(port), Some(t)) => {
                            widgets::qr_tile(ui, t, 220.0);
                            if let Some(ip) = self.chosen_ip {
                                ui.add_space(8.0);
                                chip(ui, p, Icon::Wifi, &format!("{ip}:{port}"));
                            }
                        }
                    }
                });
                if self.networks.len() > 1 {
                    ui.add_space(10.0);
                    let label = |n: &Network| format!("{} · {}", n.interface, n.ip);
                    let selected = self
                        .networks
                        .iter()
                        .find(|n| Some(n.ip) == self.chosen_ip)
                        .map(label)
                        .unwrap_or_else(|| "Choose network".into());
                    egui::ComboBox::from_id_salt("network")
                        .width(ui.available_width())
                        .selected_text(RichText::new(selected).color(p.muted))
                        .show_ui(ui, |ui| {
                            for n in &self.networks {
                                ui.selectable_value(&mut self.chosen_ip, Some(n.ip), label(n));
                            }
                        });
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if button(ui, p, Kind::Secondary, Some(Icon::Copy), "Copy link", Some(w)).clicked() {
                        if let Some(link) = &link {
                            ui.ctx().copy_text(link.clone());
                            copied = true;
                        }
                    }
                    let renew = button(ui, p, Kind::Secondary, Some(Icon::Refresh), "New code", Some(w))
                        .on_hover_text("Phones using the old code are disconnected.");
                    if renew.clicked() {
                        self.state.new_key();
                    }
                });
                ui.add_space(8.0);
                let w = ui.available_width();
                close = button(ui, p, Kind::Primary, None, "Done", Some(w)).clicked();
            });
        if copied {
            self.notify("Link copied. Open it in the phone's browser.");
        }
        if close || modal.should_close() {
            self.show_browser = false;
        }
    }

    fn show_notice(&mut self, ctx: &egui::Context, p: Palette) {
        let Some((message, since)) = &self.notice else { return };
        if since.elapsed() > Duration::from_secs(4) {
            self.notice = None;
            return;
        }
        egui::Area::new(egui::Id::unique("nearwave-notice"))
            .anchor(Align2::CENTER_BOTTOM, vec2(SIDEBAR_WIDTH / 2.0, -22.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.text)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.label(RichText::new(message.as_str()).font(regular(13.0)).color(p.bg));
                    });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = Palette::of(ui);
        let dark = ui.visuals().dark_mode;
        let window = ui.max_rect();
        let (time, focused) = ctx.input(|i| (i.time, i.focused));
        self.rescan_networks();
        self.take_dropped_files(&ctx);
        self.take_handoff(&ctx);
        self.poll_quick_share(&ctx);

        egui::Panel::left("sidebar")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.sidebar).inner_margin(Margin { left: 22, right: 22, top: 0, bottom: 18 }))
            .show(ui, |ui| self.sidebar(ui, p, focused, time));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 30, right: 30, top: 0, bottom: 18 }))
            .show(ui, |ui| self.main_area(ui, p, dark, time));

        // The title bar is hidden, so let the top strip move the window.
        let bar = Rect::from_min_size(window.min, vec2(window.width(), TITLEBAR - 6.0));
        let drag = ui.interact(bar, egui::Id::unique("nearwave-titlebar"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }

        self.request_dialog(&ctx, p, dark);
        if self.show_browser {
            self.browser_dialog(&ctx, p);
        }
        self.show_notice(&ctx, p);
        drop_overlay(&ctx, p, window);

        let busy = !lock(&self.state.transfers).is_empty()
            || lock(&self.quick_share.ui().sends).iter().any(|s| !s.state.finished());
        let next = if focused {
            Duration::from_millis(33) // the rings around this Mac
        } else if busy {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        };
        ctx.request_repaint_after(next);
    }
}

// ---------------------------------------------------------------------------
// Pieces of the window

fn device_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Tablet => Icon::Tablet,
        DeviceKind::Laptop => Icon::Laptop,
        DeviceKind::Phone | DeviceKind::Unknown => Icon::Phone,
    }
}

fn dialog_frame(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(22))
        .inner_margin(Margin::same(24))
}

/// The app icon: a dot with waves going out.
fn paint_logo(painter: &egui::Painter, rect: Rect, p: Palette) {
    painter.rect_filled(rect, CornerRadius::same(9), p.accent);
    let w = rect.width();
    let origin = pos2(rect.left() + w * 0.3, rect.center().y);
    for (i, radius) in [0.2f32, 0.36, 0.52].iter().enumerate() {
        let r = radius * w;
        let points: Vec<egui::Pos2> = (0..=16)
            .map(|k| {
                let a = -0.85 + k as f32 / 16.0 * 1.7;
                origin + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        let color = p.on_accent.gamma_multiply(1.0 - i as f32 * 0.25);
        painter.add(egui::Shape::line(points, Stroke::new(2.2, color)));
    }
    painter.circle_filled(origin, 2.6, p.on_accent);
}

fn status_line(ui: &mut egui::Ui, text: &str, color: Color32, pulse: bool, time: f64) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), regular(12.5), color);
    let size = vec2(galley.size().x + 16.0, galley.size().y.max(16.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    widgets::status_dot(ui.painter(), pos2(rect.left() + 4.0, rect.center().y), color, pulse, time);
    ui.painter().galley(pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0), galley, color);
}

fn chip(ui: &mut egui::Ui, p: Palette, icon: Icon, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::monospace(11.5), p.muted);
    let size = vec2(galley.size().x + 40.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(13), p.raised);
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(13.0));
    widgets::paint_icon(ui.painter(), icon_rect, icon, p.muted);
    ui.painter().galley(pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0), galley, p.muted);
}

/// One line of text cut to `width` with an ellipsis.
fn elided(painter: &egui::Painter, text: &str, font: egui::FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    painter.layout_job(job)
}

/// A device in the sidebar list, with an optional status dot on the right.
#[allow(clippy::too_many_arguments)]
fn device_row(
    ui: &mut egui::Ui,
    p: Palette,
    icon: Icon,
    title: &str,
    subtitle: &str,
    dot: Option<Color32>,
    time: f64,
    clickable: bool,
) -> egui::Response {
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), sense);
    let painter = ui.painter();
    if clickable && response.hovered() {
        painter.rect_filled(rect.expand2(vec2(6.0, 0.0)), CornerRadius::same(12), p.raised);
    }
    let avatar = pos2(rect.left() + 18.0, rect.center().y);
    painter.circle_filled(avatar, 18.0, p.accent_soft);
    widgets::paint_icon(painter, Rect::from_center_size(avatar, Vec2::splat(18.0)), icon, p.accent);
    let x = rect.left() + 46.0;
    let width = rect.right() - x - 20.0;
    let name = elided(painter, title, bold(13.5), p.text, width);
    painter.galley(pos2(x, rect.center().y - name.size().y - 1.0), name, p.text);
    let meta = elided(painter, subtitle, regular(11.5), p.muted, width);
    painter.galley(pos2(x, rect.center().y + 2.0), meta, p.muted);
    if let Some(color) = dot {
        widgets::status_dot(painter, pos2(rect.right() - 6.0, rect.center().y), color, true, time);
    }
    if clickable { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// Explains why a phone may be missing: it is set to share with contacts only.
fn hidden_hint(ui: &mut egui::Ui, p: Palette, count: usize, only_hidden: bool) {
    let more = if only_hidden { "" } else { " more" };
    let devices = if count == 1 { "device" } else { "devices" };
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let title = format!("{count}{more} hidden {devices} nearby");
            ui.label(RichText::new(title).font(bold(12.5)).color(p.text));
            let text = "Is your phone missing? In its Quick Share settings, let Everyone share with you.";
            ui.label(RichText::new(text).font(regular(12.0)).color(p.muted));
        })
        .response
        .on_hover_text(
            "Phones set to share with Contacts only or Your devices hide their names, \
             so only their contacts can list them.",
        );
}

/// A round device button with its name under it, for "Send to".
fn device_bubble(ui: &mut egui::Ui, p: Palette, d: &NearbyDevice) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(96.0, 108.0), Sense::click());
    let painter = ui.painter();
    let c = pos2(rect.center().x, rect.top() + 34.0);
    let hovered = response.hovered();
    if hovered {
        painter.circle_filled(c, 36.0, p.accent.gamma_multiply(0.16));
    }
    painter.circle_filled(c, 30.0, if hovered { p.accent } else { p.accent_soft });
    let icon_color = if hovered { p.on_accent } else { p.accent };
    widgets::paint_icon(painter, Rect::from_center_size(c, Vec2::splat(26.0)), device_icon(d.kind), icon_color);
    let name = elided(painter, &d.name, bold(12.5), p.text, rect.width());
    painter.galley(pos2(rect.center().x - name.size().x / 2.0, rect.top() + 72.0), name, p.text);
    let sub = if d.via_qr { "Scanned code" } else { "Quick Share" };
    painter.text(pos2(rect.center().x, rect.top() + 98.0), Align2::CENTER_CENTER, sub, regular(11.0), p.muted);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Send to {}", d.name))
}

fn section_header(ui: &mut egui::Ui, p: Palette, title: &str, subtitle: &str, actions: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(title).font(bold(19.0)).color(p.text));
            ui.label(RichText::new(subtitle).font(regular(12.5)).color(p.muted));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| actions(ui));
    });
}

/// What sits at the left of a list row.
enum Leading<'a> {
    /// A colored tile showing the file's type.
    File(&'a str),
    /// An icon in a circle.
    Round(Icon),
}

fn paint_leading(painter: &egui::Painter, p: Palette, dark: bool, leading: &Leading, rect: Rect) {
    match leading {
        Leading::File(name) => widgets::file_tile(painter, rect, dark, name),
        Leading::Round(icon) => {
            painter.circle_filled(rect.center(), rect.width() / 2.0, p.accent_soft);
            let icon_rect = Rect::from_center_size(rect.center(), rect.size() * 0.48);
            widgets::paint_icon(painter, icon_rect, *icon, p.accent);
        }
    }
}

/// One item in a list: leading tile, title, details line, optional progress, buttons on the right.
#[allow(clippy::too_many_arguments)]
fn item_row(
    ui: &mut egui::Ui,
    p: Palette,
    dark: bool,
    leading: Leading,
    title: &str,
    meta: &str,
    meta_color: Color32,
    progress: Option<f32>,
    actions: impl FnOnce(&mut egui::Ui),
) {
    let height = if progress.is_some() { 66.0 } else { 58.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(12), p.raised);
    }
    let tile = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 20.0), Vec2::splat(40.0));
    paint_leading(ui.painter(), p, dark, &leading, tile);

    let actions_width = 76.0;
    let text_rect = Rect::from_min_max(
        pos2(tile.right() + 14.0, rect.top()),
        pos2(rect.right() - actions_width - 8.0, rect.bottom()),
    );
    ui.scope_builder(UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)), |ui| {
        let content = if progress.is_some() { 46.0 } else { 36.0 };
        ui.add_space((height - content) / 2.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add(Label::new(RichText::new(title).font(bold(13.5)).color(p.text)).truncate().selectable(false));
        if let Some(fraction) = progress {
            let w = ui.available_width().min(360.0);
            widgets::progress(ui, p, fraction, w);
        }
        ui.add(Label::new(RichText::new(meta).font(regular(12.0)).color(meta_color)).truncate().selectable(false));
    });
    let actions_rect = Rect::from_min_max(
        pos2(rect.right() - actions_width - 8.0, rect.top()),
        pos2(rect.right() - 8.0, rect.bottom()),
    );
    ui.scope_builder(UiBuilder::new().max_rect(actions_rect).layout(Layout::right_to_left(Align::Center)), actions);
}

/// A smaller row for the request dialog: tile, name, and size on the right.
fn compact_row(ui: &mut egui::Ui, p: Palette, dark: bool, leading: Leading, title: &str, meta: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let painter = ui.painter();
    let tile = Rect::from_min_size(pos2(rect.left(), rect.center().y - 16.0), Vec2::splat(32.0));
    paint_leading(painter, p, dark, &leading, tile);
    let x = tile.right() + 12.0;
    let meta = painter.layout_no_wrap(meta.to_owned(), regular(12.0), p.muted);
    let meta_w = meta.size().x;
    let name = elided(painter, title, bold(13.0), p.text, rect.right() - x - meta_w - 12.0);
    painter.galley(pos2(x, rect.center().y - name.size().y / 2.0), name, p.text);
    painter.galley(pos2(rect.right() - meta_w, rect.center().y - meta.size().y / 2.0), meta, p.muted);
}

/// The big dashed area shown when nothing is ready to send. Click to pick files.
fn drop_zone(ui: &mut egui::Ui, p: Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 178.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(18), if hovered { p.raised } else { p.surface });
    let border = if hovered { p.accent } else { p.line.gamma_multiply(1.6) };
    painter.extend(egui::Shape::dashed_line(&rounded_path(rect.shrink(1.0), 18.0), Stroke::new(1.5, border), 7.0, 5.0));

    let c = rect.center() - vec2(0.0, 22.0);
    painter.circle_filled(c, 24.0, p.accent_soft);
    widgets::paint_icon(painter, Rect::from_center_size(c, Vec2::splat(20.0)), Icon::Up, p.accent);
    painter.text(c + vec2(0.0, 44.0), Align2::CENTER_CENTER, "Drop files here", bold(15.0), p.text);
    let hint = "or click to choose, then pick a nearby phone";
    painter.text(c + vec2(0.0, 66.0), Align2::CENTER_CENTER, hint, regular(12.5), p.muted);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn empty_state(ui: &mut egui::Ui, p: Palette, icon: Icon, title: &str, detail: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
    let painter = ui.painter();
    let c = rect.center() - vec2(0.0, 18.0);
    painter.circle_filled(c, 24.0, p.raised);
    widgets::paint_icon(painter, Rect::from_center_size(c, Vec2::splat(20.0)), icon, p.muted);
    painter.text(c + vec2(0.0, 42.0), Align2::CENTER_CENTER, title, bold(14.0), p.text);
    painter.text(c + vec2(0.0, 62.0), Align2::CENTER_CENTER, detail, regular(12.5), p.muted);
}

/// Shown over the whole window while files are dragged over it.
fn drop_overlay(ctx: &egui::Context, p: Palette, window: Rect) {
    if !ctx.input(|i| !i.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("nearwave-drop")));
    painter.rect_filled(window, 0.0, p.bg.gamma_multiply(0.92));
    let zone = window.shrink(18.0);
    painter.rect_filled(zone, CornerRadius::same(22), p.accent.gamma_multiply(0.08));
    painter.extend(egui::Shape::dashed_line(&rounded_path(zone, 22.0), Stroke::new(2.0, p.accent), 10.0, 7.0));
    let c = window.center() - vec2(0.0, 20.0);
    painter.circle_filled(c, 34.0, p.accent);
    widgets::paint_icon(&painter, Rect::from_center_size(c, Vec2::splat(28.0)), Icon::Down, p.on_accent);
    painter.text(c + vec2(0.0, 62.0), Align2::CENTER_CENTER, "Drop to add to Send", bold(20.0), p.text);
}

/// Points around a rounded rectangle, closed, for dashed outlines.
fn rounded_path(rect: Rect, radius: f32) -> Vec<egui::Pos2> {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (pos2(rect.right() - r, rect.top() + r), -90.0f32),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (pos2(rect.left() + r, rect.top() + r), 180.0),
    ];
    let mut points = Vec::new();
    for (center, start) in corners {
        for step in 0..=8 {
            let a = (start + step as f32 * 90.0 / 8.0).to_radians();
            points.push(center + vec2(a.cos(), a.sin()) * r);
        }
    }
    points.push(points[0]);
    points
}

// ---------------------------------------------------------------------------
// Helpers

/// Files for the demo: two in the Send tray (empty files in a temporary folder),
/// and a few received items.
fn fill_demo(state: &State) {
    let dir = std::env::temp_dir().join("nearwave-demo");
    let _ = std::fs::create_dir_all(&dir);
    let mut tray = Vec::new();
    for (name, size) in [("Beach day.heic", 2_400_000), ("Trip itinerary.pdf", 182_000)] {
        let path = dir.join(name);
        if let Ok(file) = std::fs::File::create(&path) {
            let _ = file.set_len(size);
            tray.push(path);
        }
    }
    state.share_paths(tray);
    let ago = |secs| std::time::SystemTime::now() - Duration::from_secs(secs);
    let received = |name: &str, size, from: &str, secs, text: Option<&str>| server::ReceivedFile {
        name: name.into(),
        path: dir.join(name),
        size,
        from: from.into(),
        at: ago(secs),
        text: text.map(String::from),
    };
    lock(&state.inbox).extend([
        received("Screenshot_20261212.png", 1_240_000, "Galaxy S24", 3_900, None),
        received("Link", 0, "Pixel 9 Pro", 1_500, Some("https://github.com/")),
        received("PXL_20261212_181502.jpg", 4_812_000, "Pixel 9 Pro", 95, None),
    ]);
}

fn find_networks() -> Vec<Network> {
    let mut found: Vec<Network> = local_ip_address::list_afinet_netifas()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(interface, ip)| match ip {
            IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(Network { interface, ip }),
            _ => None,
        })
        .collect();
    found.sort_by_key(|n| (n.interface.starts_with("utun"), n.interface.clone()));
    found.dedup_by_key(|n| n.ip);
    found
}

fn default_ip(networks: &[Network]) -> Option<IpAddr> {
    let preferred = local_ip_address::local_ip().ok();
    networks
        .iter()
        .find(|n| Some(n.ip) == preferred)
        .or_else(|| networks.first())
        .map(|n| n.ip)
}

/// A QR code as a texture, one pixel per module (scaled up crisply when drawn).
fn qr_texture(ctx: &egui::Context, text: &str) -> Option<egui::TextureHandle> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let modules = code.width();
    let border = 2;
    let side = modules + border * 2;
    let mut rgb = vec![255u8; side * side * 3];
    for (i, color) in code.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            let (x, y) = (i % modules + border, i / modules + border);
            let at = (y * side + x) * 3;
            rgb[at..at + 3].copy_from_slice(&[0x0B, 0x0E, 0x13]);
        }
    }
    let image = egui::ColorImage::from_rgb([side, side], &rgb);
    Some(ctx.load_texture(format!("qr-{text}"), image, egui::TextureOptions::NEAREST))
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

fn speed_text(bytes_per_sec: f64) -> String {
    if bytes_per_sec < 1.0 { String::new() } else { format!(" · {}/s", human_size(bytes_per_sec as u64)) }
}

fn ago(secs: u64) -> String {
    match secs {
        0..=9 => "just now".into(),
        10..=59 => format!("{secs} s ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    }
}

fn pretty_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}
