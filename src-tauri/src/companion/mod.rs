//! Phone access — browser-first, over the church LAN.
//!
//! The desktop app serves small mobile pages (no app store, nothing to
//! install): a phone on the same Wi-Fi opens `http://<pc-ip>:<port>/` and
//! signs in with a PIN. The admin PIN gives the remote control (displays,
//! search, suggestions, announcements, who is connected); the viewer PIN gives a
//! full-screen, watch-only copy of what is being displayed. See `access`.

mod access;
pub mod obs;
pub mod search;

use crate::commands::{self, NotifyPayload};
use crate::content::ContentStore;
use crate::display::{self, DisplayManager};
use crate::session::ServiceState;
use access::{Access, LoginError, Phone, Role};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// How often the server threads check that the server still works.
const TICK: Duration = Duration::from_millis(80);
/// Several threads, so one slow phone cannot freeze everybody else.
const WORKERS: usize = 4;
/// A phone that has already seen the current state waits this long for a
/// change before it is told "nothing new" and asks again. Must stay below
/// access::ONLINE_WINDOW, or waiting phones would look away.
const HOLD: Duration = Duration::from_secs(8);
/// How often waiting phones are checked for news: the longest a change takes
/// to leave this PC.
const WAKE: Duration = Duration::from_millis(60);
const MAX_BODY: u64 = 16 * 1024;
const PORTS: [u16; 6] = [8787, 8788, 8789, 8790, 8791, 8792];
/// The fonts that come with the app; phones can have these and no other file.
const FONTS_CSS: &str = include_str!("../../../src/fonts.css");
const COOKIE: &str = "bl_session";
const ADMIN_PIN_KEY: &str = "companion_admin_pin";
const VIEWER_PIN_KEY: &str = "companion_viewer_pin";
const VIEW_SLOT_KEY: &str = "companion_view_slot";

/// Managed handle: the running server (if any), its address and PINs, the
/// signed-in phones, and what viewers are shown.
#[derive(Default)]
pub struct CompanionHandle {
    server: Mutex<Option<Arc<Server>>>,
    info: Mutex<Option<ServerInfo>>,
    access: Mutex<Access>,
    /// Which display viewers see: 1-5, or 0 = follow the active display.
    view_slot: AtomicU8,
    /// Announcement currently over each display, for phones that poll.
    notices: Mutex<HashMap<u8, (NotifyPayload, Instant)>>,
}

/// A phone's request that is held until there is something new to answer.
/// Parked requests cost no thread; one thread answers them all.
struct Parked {
    request: tiny_http::Request,
    token: String,
    role: Role,
    path: &'static str,
    seen: String,
    since: Instant,
}

type Waiting = Mutex<Vec<Parked>>;

/// Runs from the first time phone access is turned on until the app closes.
/// While access is off it answers only "off". Closing it instead would leave
/// connected phones hanging: tiny_http keeps their connections open and goes
/// on reading requests from them that nobody would answer.
struct Server {
    http: tiny_http::Server,
    port: u16,
    on: AtomicBool,
    /// It can take no more phones; the next start makes a new one.
    broken: AtomicBool,
    waiting: Waiting,
}

impl Server {
    fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed) && !self.is_broken()
    }

    fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
struct ServerInfo {
    url: String,
    admin_pin: String,
    viewer_pin: String,
    qr_svg: String,
    firewall_ok: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CompanionInfo {
    pub running: bool,
    /// The address to open. Never contains a PIN.
    pub url: Option<String>,
    pub admin_pin: Option<String>,
    pub viewer_pin: Option<String>,
    /// QR code (SVG) of the address.
    pub qr_svg: Option<String>,
    /// False when the Windows Firewall rule could not be confirmed — the
    /// phone then cannot reach the server even on the same Wi-Fi.
    pub firewall_ok: bool,
    pub view_slot: u8,
    pub phones: Vec<Phone>,
}

impl CompanionHandle {
    /// Full status for the UI.
    pub fn status(&self) -> CompanionInfo {
        let running = self.server.lock().as_ref().is_some_and(|s| s.is_on());
        let info = self.info.lock().clone().filter(|_| running);
        CompanionInfo {
            running,
            url: info.as_ref().map(|i| i.url.clone()),
            admin_pin: info.as_ref().map(|i| i.admin_pin.clone()),
            viewer_pin: info.as_ref().map(|i| i.viewer_pin.clone()),
            firewall_ok: info.as_ref().map_or(true, |i| i.firewall_ok),
            qr_svg: info.map(|i| i.qr_svg),
            view_slot: self.view_slot.load(Ordering::Relaxed),
            phones: self.access.lock().phones(Instant::now()),
        }
    }

    pub fn remove_phone(&self, id: u64) -> bool {
        self.access.lock().remove(id)
    }

    pub fn remove_viewers(&self) {
        self.access.lock().remove_viewers();
    }

    pub fn set_view_slot(&self, store: &ContentStore, slot: u8) -> Result<(), String> {
        if slot > 5 {
            return Err("slot must be 0-5".into());
        }
        self.view_slot.store(slot, Ordering::Relaxed);
        store
            .set_setting(VIEW_SLOT_KEY, &slot.to_string())
            .map_err(|e| e.to_string())
    }

    /// Replace both PINs and sign every phone out.
    pub fn new_pins(&self, store: &ContentStore) -> Result<(), String> {
        let admin = access::random_pin(access::ADMIN_PIN_LEN);
        let viewer = access::random_pin(access::VIEWER_PIN_LEN);
        store.set_setting(ADMIN_PIN_KEY, &admin).map_err(|e| e.to_string())?;
        store.set_setting(VIEWER_PIN_KEY, &viewer).map_err(|e| e.to_string())?;
        if let Some(i) = self.info.lock().as_mut() {
            i.admin_pin = admin.clone();
            i.viewer_pin = viewer.clone();
        }
        self.access.lock().reset(admin, viewer);
        Ok(())
    }

    fn notice_for(&self, slot: u8) -> Option<String> {
        let mut notices = self.notices.lock();
        let expired = notices.get(&slot).is_some_and(|(n, at)| {
            n.duration_ms > 0 && at.elapsed() >= Duration::from_millis(n.duration_ms)
        });
        if expired {
            notices.remove(&slot);
        }
        notices.get(&slot).map(|(n, _)| n.text.clone())
    }
}

/// Show (or, with empty text, hide) an announcement on a display and on the
/// phones watching it.
pub fn announce(app: &AppHandle, payload: NotifyPayload) {
    if let Some(handle) = app.try_state::<CompanionHandle>() {
        let mut notices = handle.notices.lock();
        if payload.text.is_empty() {
            notices.remove(&payload.slot);
        } else {
            notices.insert(payload.slot, (payload.clone(), Instant::now()));
        }
    }
    let _ = app.emit("display-notify", payload);
}

/// Best-effort LAN IP: ask the OS which local interface would route to the
/// internet (no packet is actually sent for UDP "connect").
fn lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    Some(addr.ip().to_string())
}

/// The saved PIN, or a new one if none (or a malformed one) is stored.
fn saved_pin(store: &ContentStore, key: &str, len: usize) -> String {
    if let Ok(Some(saved)) = store.get_setting(key) {
        if saved.len() == len && saved.chars().all(|c| c.is_ascii_digit()) {
            return saved;
        }
    }
    let pin = access::random_pin(len);
    let _ = store.set_setting(key, &pin);
    pin
}

/// Bind the usual port. Right after the app restarts it can stay busy for a
/// moment, so wait briefly before moving on — a changed port would break saved links.
fn bind() -> Option<(tiny_http::Server, u16)> {
    for _ in 0..5 {
        if let Ok(s) = tiny_http::Server::http(("0.0.0.0", PORTS[0])) {
            return Some((s, PORTS[0]));
        }
        std::thread::sleep(TICK);
    }
    PORTS[1..]
        .iter()
        .find_map(|p| tiny_http::Server::http(("0.0.0.0", *p)).ok().map(|s| (s, *p)))
}

/// The running server, or a new one on its own threads.
fn server(app: &AppHandle, handle: &CompanionHandle) -> Option<Arc<Server>> {
    let mut current = handle.server.lock();
    if let Some(server) = current.as_ref().filter(|s| !s.is_broken()) {
        return Some(server.clone());
    }
    let (http, port) = bind()?;
    let server = Arc::new(Server {
        http,
        port,
        on: AtomicBool::new(false),
        broken: AtomicBool::new(false),
        waiting: Waiting::default(),
    });
    {
        let (app, server) = (app.clone(), server.clone());
        std::thread::spawn(move || answer_waiting(&app, &server));
    }
    for _ in 0..WORKERS {
        let (app, server) = (app.clone(), server.clone());
        std::thread::spawn(move || serve(&app, &server));
    }
    *current = Some(server.clone());
    Some(server)
}

/// Turn phone access on. If it was on already, everyone is signed out.
pub fn start(app: &AppHandle, handle: &CompanionHandle, store: &ContentStore) -> Result<CompanionInfo, String> {
    stop(handle);
    let admin_pin = saved_pin(store, ADMIN_PIN_KEY, access::ADMIN_PIN_LEN);
    let viewer_pin = saved_pin(store, VIEWER_PIN_KEY, access::VIEWER_PIN_LEN);
    let view_slot = store
        .get_setting(VIEW_SLOT_KEY)
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|s| *s <= 5)
        .unwrap_or(0);
    handle.view_slot.store(view_slot, Ordering::Relaxed);

    let Some(server) = server(app, handle) else {
        return Err("no free port in 8787-8792 for the phone server".into());
    };
    let ip = lan_ip().unwrap_or_else(|| "127.0.0.1".into());
    let url = format!("http://{ip}:{}", server.port);
    let firewall_ok = ensure_firewall_rule();

    handle.access.lock().reset(admin_pin.clone(), viewer_pin.clone());
    *handle.info.lock() = Some(ServerInfo {
        qr_svg: qr_svg(&url),
        url,
        admin_pin,
        viewer_pin,
        firewall_ok,
    });
    server.on.store(true, Ordering::Relaxed);
    Ok(handle.status())
}

pub fn stop(handle: &CompanionHandle) {
    if let Some(server) = handle.server.lock().as_ref() {
        server.on.store(false, Ordering::Relaxed);
    }
    *handle.info.lock() = None;
    handle.access.lock().reset(String::new(), String::new());
}

fn header_value(request: &tiny_http::Request, name: &'static str) -> String {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default()
}

fn session_token(cookies: &str) -> &str {
    cookies
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map_or("", |(_, v)| v)
}

/// Minimal SVG QR code of the connection link (scannable from the phone).
fn qr_svg(text: &str) -> String {
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else {
        return String::new();
    };
    let n = code.size(); // i32
    let border: i32 = 2;
    let dim = n + border * 2;
    let mut path = String::new();
    for y in 0..n {
        for x in 0..n {
            if code.get_module(x, y) {
                let (px, py) = (x + border, y + border);
                path.push_str(&format!("M{px},{py}h1v1h-1z"));
            }
        }
    }
    let head = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges"><rect width="{dim}" height="{dim}" fill="#ffffff"/>"##
    );
    let tail = format!(r##"<path d="{path}" fill="#000000"/></svg>"##);
    head + &tail
}

/// Best effort: make sure Windows Firewall allows inbound connections to
/// the app. Returns true when a rule exists (or was just added). Adding a
/// rule needs one UAC confirmation — declined or failed, we say so.
fn ensure_firewall_rule() -> bool {
    const RULE: &str = "BibleLive Companion";
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(_) => return false,
    };
    let rule_exists = |output: &std::process::Output| {
        String::from_utf8_lossy(&output.stdout)
            .to_lowercase()
            .contains(&RULE.to_lowercase())
    };
    let query = || {
        std::process::Command::new("netsh")
            .args(["advfirewall", "firewall", "show", "rule", &format!("name={RULE}")])
            .output()
    };
    match query() {
        Ok(out) if rule_exists(&out) => return true,
        _ => {}
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!(
            "Start-Process netsh -ArgumentList 'advfirewall firewall add rule name=\"{RULE}\" dir=in action=allow program=\"{}\" enable=yes profile=any' -Verb RunAs -Wait",
            exe.display()
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    matches!(query(), Ok(out) if rule_exists(&out))
}

fn serve(app: &AppHandle, server: &Server) {
    while !server.is_broken() {
        match server.http.recv_timeout(TICK) {
            Ok(Some(request)) if server.is_on() => handle_request(request, app, &server.waiting),
            Ok(Some(request)) => respond_off(request),
            Ok(None) => {}
            Err(e) => {
                eprintln!("[companion] cannot take more phones: {e}");
                server.broken.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// The answer to everything while phone access is off.
fn respond_off(request: tiny_http::Request) {
    if request.url() == "/" {
        // Comes back by itself once access is on again.
        respond(request, 503, "text/html; charset=utf-8", include_str!("off.html").into(), None);
    } else {
        respond_json(request, 503, err("Phone access is turned off."));
    }
}

/// Changes whenever the text does. Sent along with it, and sent back by the
/// phone as `?seen=` to ask for whatever comes next.
fn version_of(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:x}", h.finish())
}

fn respond_state(request: tiny_http::Request, json: String, version: &str) {
    let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
    let _ = request.respond(
        tiny_http::Response::from_data(json.into_bytes())
            .with_header(header("Content-Type", "application/json"))
            .with_header(header("Cache-Control", "no-store"))
            .with_header(header("X-Version", version)),
    );
}

/// Answer at once if the phone is behind, otherwise hold the request.
fn state_or_wait(
    request: tiny_http::Request,
    waiting: &Waiting,
    json: String,
    path: &'static str,
    role: Role,
    token: &str,
) {
    let version = version_of(&json);
    let seen = request.url().split_once("?seen=").map_or("", |(_, v)| v).to_string();
    if seen != version {
        return respond_state(request, json, &version);
    }
    waiting.lock().push(Parked { request, token: token.into(), role, path, seen, since: Instant::now() });
}

/// Answers held requests as soon as their page changes, the phone loses its
/// access, or they have waited long enough.
fn answer_waiting(app: &AppHandle, server: &Server) {
    let handle = app.state::<CompanionHandle>();
    let waiting = &server.waiting;
    while !server.is_broken() {
        std::thread::sleep(WAKE);
        // Checked before access is: turning it off also signs everyone out,
        // and "off" is the truer answer.
        if !server.is_on() {
            let held = std::mem::take(&mut *waiting.lock());
            held.into_iter().for_each(|p| respond_off(p.request));
            continue;
        }
        if waiting.lock().is_empty() {
            continue;
        }
        // The same for every phone, so each is made at most once a round.
        let mut pages: HashMap<&'static str, (String, String)> = HashMap::new();
        let mut ready = Vec::new();
        {
            let mut held = waiting.lock();
            let mut i = 0;
            while i < held.len() {
                let p = &held[i];
                let allowed = handle.access.lock().role_of(&p.token) == Some(p.role);
                let page = pages.entry(p.path).or_insert_with(|| {
                    let json = if p.path == "/state" { snapshot(app, &handle) } else { phone_snapshot(app, &handle) };
                    let version = version_of(&json);
                    (json, version)
                });
                if !allowed || page.1 != p.seen || p.since.elapsed() >= HOLD {
                    ready.push((held.swap_remove(i), allowed));
                } else {
                    i += 1;
                }
            }
        }
        // Written after the lock is released: a slow phone must not hold up
        // the ones that are only just asking.
        for (p, allowed) in ready {
            let (json, version) = &pages[p.path];
            if !allowed {
                respond_json(p.request, 403, err("signed out"));
            } else if *version != p.seen {
                respond_state(p.request, json.clone(), version);
            } else {
                let _ = p.request.respond(tiny_http::Response::empty(204));
            }
        }
    }
    let held = std::mem::take(&mut *waiting.lock());
    held.into_iter().for_each(|p| respond_off(p.request));
}

fn respond(request: tiny_http::Request, status: u16, content_type: &str, body: Vec<u8>, cookie: Option<String>) {
    let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
    // "/" depends on who is signed in, so nothing here may be cached.
    let mut r = tiny_http::Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", content_type))
        .with_header(header("Cache-Control", "no-store"));
    if let Some(c) = cookie {
        r = r.with_header(header("Set-Cookie", &c));
    }
    let _ = request.respond(r);
}

fn respond_json(request: tiny_http::Request, status: u16, json: String) {
    respond(request, status, "application/json", json.into_bytes(), None);
}

fn read_body(request: &mut tiny_http::Request) -> String {
    let mut body = String::new();
    let _ = request.as_reader().take(MAX_BODY).read_to_string(&mut body);
    body
}

fn handle_request(mut request: tiny_http::Request, app: &AppHandle, waiting: &Waiting) {
    use tiny_http::Method::{Get, Post};
    let method = request.method().clone();
    let path = request.url().split('?').next().unwrap_or("/").to_string();
    let handle = app.state::<CompanionHandle>();
    let cookies = header_value(&request, "Cookie");
    let token = session_token(&cookies);
    let role = handle.access.lock().check(token, Instant::now());

    match (&method, path.as_str(), role) {
        (Get, "/", _) => {
            let page = match role {
                None => include_str!("login.html"),
                Some(Role::Admin) => include_str!("page.html"),
                Some(Role::Viewer) => include_str!("viewer.html"),
            };
            respond(request, 200, "text/html; charset=utf-8", page.into(), None);
        }
        (Post, "/login", _) => {
            #[derive(serde::Deserialize)]
            struct Login {
                pin: String,
                #[serde(default)]
                name: String,
            }
            let Ok(l) = serde_json::from_str::<Login>(&read_body(&mut request)) else {
                return respond_json(request, 400, err("bad request"));
            };
            let Some(ip) = request.remote_addr().map(|a| a.ip()) else {
                return respond_json(request, 400, err("unknown address"));
            };
            let ua = header_value(&request, "User-Agent");
            let result = handle.access.lock().login(ip, &l.pin, &l.name, &ua, Instant::now());
            match result {
                Ok(token) => {
                    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=43200");
                    respond(request, 200, "application/json", ok().into(), Some(cookie));
                }
                Err(LoginError::WrongPin) => respond_json(request, 403, err("That PIN is not right.")),
                Err(LoginError::LockedOut) => {
                    respond_json(request, 429, err("Too many tries. Wait a minute, then try again."))
                }
                Err(LoginError::Full) => respond_json(request, 503, err("Too many phones are connected.")),
            }
        }
        (Post, "/logout", _) => {
            handle.access.lock().logout(token);
            respond_json(request, 200, ok());
        }
        // Everything below needs a signed-in phone.
        (_, _, None) => respond_json(request, 403, err("signed out")),
        (Get, "/view", Some(role)) => {
            state_or_wait(request, waiting, phone_snapshot(app, &handle), "/view", role, token)
        }
        (Get, "/img/content" | "/img/bg", Some(_)) => {
            let slot = viewed_slot(app, handle.view_slot.load(Ordering::Relaxed));
            respond_image(request, app, slot, path == "/img/bg")
        }
        (Get, "/fonts.css", Some(_)) => {
            // The app's own list. Phones show the words in another font until
            // the right one has arrived, instead of showing nothing.
            let css = FONTS_CSS.replace("@font-face {", "@font-face { font-display: swap;");
            respond(request, 200, "text/css; charset=utf-8", css.into(), None);
        }
        (Get, p, Some(_)) if is_font(p) => respond_font(request, app, p.into()),
        (Get, "/state", Some(Role::Admin)) => {
            state_or_wait(request, waiting, snapshot(app, &handle), "/state", Role::Admin, token)
        }
        (Post, "/cmd", Some(Role::Admin)) => {
            let reply = run_command(app, &read_body(&mut request));
            respond_json(request, 200, reply);
        }
        (_, "/state" | "/cmd", Some(Role::Viewer)) => respond_json(request, 403, err("admins only")),
        _ => respond_json(request, 404, err("not found")),
    }
}

/// The display meant by a choice: itself, or for 0 the active one.
fn viewed_slot(app: &AppHandle, choice: u8) -> u8 {
    match choice {
        0 => app.state::<DisplayManager>().active_display(),
        n => n,
    }
}

/// What a display is showing right now.
fn viewed_content(app: &AppHandle, slot: u8) -> display::SlotContentEvent {
    let view = app.state::<DisplayManager>().slots().swap_remove(slot.clamp(1, 5) as usize - 1);
    let mut content = view.content;
    content.blank |= view.blank || content.kind == "blank";
    content
}

/// Changes whenever the picture does, so phones know to reload it.
fn image_url(kind: &str, path: &str) -> String {
    format!("/img/{kind}?v={}", version_of(path))
}

/// The viewer's copy of the screen. File paths on this PC are never sent, and
/// a blanked display sends no text at all.
fn viewer_snapshot(app: &AppHandle, slot: u8, notice: Option<String>) -> serde_json::Value {
    let c = viewed_content(app, slot);
    if c.blank {
        return serde_json::json!({ "ok": true, "blank": true, "notice": notice });
    }
    serde_json::json!({
        "ok": true,
        "blank": false,
        "notice": notice,
        "kind": c.kind,
        "title": c.title,
        "label": c.label,
        "credit": c.credit,
        "lines": c.lines,
        "verses": c.verses,
        "version": c.version,
        "pair": c.pair,
        "image": c.image_path.as_deref().map(|p| image_url("content", p)),
        "bg": c.style.bg_image.as_deref().map(|p| image_url("bg", p)),
        "style": {
            "fontFamily": c.style.font_family,
            "fontSize": c.style.font_size,
            "textColor": c.style.text_color,
            "bgColor": c.style.bg_color,
            "align": c.style.align,
            "textShadow": c.style.text_shadow,
        },
    })
}

fn phone_snapshot(app: &AppHandle, handle: &CompanionHandle) -> String {
    let slot = viewed_slot(app, handle.view_slot.load(Ordering::Relaxed));
    viewer_snapshot(app, slot, handle.notice_for(slot)).to_string()
}

fn respond_image(request: tiny_http::Request, app: &AppHandle, slot: u8, bg: bool) {
    let c = viewed_content(app, slot);
    let path = if c.blank {
        None
    } else if bg {
        c.style.bg_image
    } else {
        c.image_path
    };
    let loaded = path.and_then(|p| {
        let ext = p.rsplit('.').next()?.to_lowercase();
        let mime = match ext.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            _ => return None,
        };
        Some((mime, std::fs::read(p).ok()?))
    });
    match loaded {
        Some((mime, bytes)) => respond(request, 200, mime, bytes, None),
        None => respond_json(request, 404, err("no image")),
    }
}

fn is_font(path: &str) -> bool {
    path.starts_with("/fonts/") && FONTS_CSS.contains(&format!("url(\"{path}\")"))
}

/// A font, compressed. That takes a moment, so it is done once, not for
/// every phone.
fn packed_font(app: &AppHandle, path: &str) -> Option<Arc<Vec<u8>>> {
    static PACKED: Mutex<Option<HashMap<String, Arc<Vec<u8>>>>> = Mutex::new(None);
    let mut packed = PACKED.lock();
    let packed = packed.get_or_insert_with(HashMap::new);
    if let Some(font) = packed.get(path) {
        return Some(font.clone());
    }
    let font = app.asset_resolver().get(path.into())?;
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, &font.bytes).ok()?;
    let font = Arc::new(gz.finish().ok()?);
    packed.insert(path.into(), font.clone());
    Some(font)
}

/// Fonts are large, so each is sent on its own thread (phones on slow Wi-Fi
/// must not hold up the others) and kept by the phone for a week.
fn respond_font(request: tiny_http::Request, app: &AppHandle, path: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(font) = packed_font(&app, &path) else {
            return respond_json(request, 404, err("no such font"));
        };
        let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
        let _ = request.respond(
            tiny_http::Response::from_data(font.as_slice())
                .with_header(header("Content-Type", "font/ttf"))
                .with_header(header("Content-Encoding", "gzip"))
                .with_header(header("Cache-Control", "private, max-age=604800")),
        );
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StateSnapshot<'a> {
    ok: bool,
    slots: &'a [display::SlotView],
    suggestions: Vec<crate::intelligence::Suggestion>,
    phones: Vec<Phone>,
}

fn snapshot(app: &AppHandle, handle: &CompanionHandle) -> String {
    let slots = app.state::<DisplayManager>().slots();
    let service = app.state::<Arc<ServiceState>>();
    let snap = StateSnapshot {
        ok: true,
        slots: &slots,
        phones: handle.access.lock().phones(Instant::now()),
        suggestions: service
            .pending_suggestions()
            .into_iter()
            .filter(|s| s.status == "pending")
            .collect(),
    };
    serde_json::to_string(&snap).unwrap_or_else(|_| r#"{"ok":false}"#.into())
}

/// Execute one remote command. Kept intentionally small: the same safety
/// rules as the desktop UI apply (LOCK is respected by the engine itself).
fn run_command(app: &AppHandle, body: &str) -> String {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Cmd {
        action: String,
        slot: Option<u8>,
        delta: Option<i32>,
        #[serde(default)]
        value: Option<serde_json::Value>,
        id: Option<String>,
        phone: Option<u64>,
        text: Option<String>,
        item_id: Option<String>,
        key: Option<String>,
        duration_ms: Option<u64>,
    }
    let Ok(cmd) = serde_json::from_str::<Cmd>(body) else {
        return r#"{"ok":false,"error":"bad command"}"#.into();
    };
    let mgr = app.state::<DisplayManager>();
    let service = app.state::<Arc<ServiceState>>();

    match cmd.action.as_str() {
        "step" => {
            let Some(slot) = cmd.slot else { return err("slot required") };
            if (1..=5).contains(&slot) {
                if mgr.step(slot, cmd.delta.unwrap_or(1)) {
                    display::emit_slot(app, slot, mgr.inner());
                }
                ok()
            } else {
                err("slot out of range")
            }
        }
        "jump" => {
            let (Some(slot @ 1..=5), Some(key)) = (cmd.slot, cmd.key) else { return err("slot and key required") };
            if mgr.jump(slot, &key) {
                display::emit_slot(app, slot, mgr.inner());
            }
            ok()
        }
        "blank" => {
            let Some(slot) = cmd.slot else { return err("slot required") };
            let blank = cmd.value.and_then(|v| v.as_bool()).unwrap_or(true);
            if (1..=5).contains(&slot) {
                mgr.set_blank(slot, blank);
                display::emit_slot(app, slot, mgr.inner());
                ok()
            } else {
                err("slot out of range")
            }
        }
        "blankAll" => {
            let blank = cmd.value.and_then(|v| v.as_bool()).unwrap_or(true);
            for slot in 1..=5u8 {
                mgr.set_blank(slot, blank);
                display::emit_slot(app, slot, mgr.inner());
            }
            ok()
        }
        "setActive" => {
            let Some(slot) = cmd.slot else { return err("slot required") };
            if (1..=5).contains(&slot) {
                mgr.set_active_display(slot);
                display::emit_all_slots(app, mgr.inner());
                ok()
            } else {
                err("slot out of range")
            }
        }
        "search" => {
            match search::find(app.state::<ContentStore>().inner(), cmd.text.as_deref().unwrap_or_default()) {
                Ok(found) => serde_json::json!({ "ok": true, "found": found }).to_string(),
                Err(e) => err(&e.to_string()),
            }
        }
        "showItem" => {
            let (Some(slot), Some(item_id), Some(key)) = (cmd.slot, cmd.item_id, cmd.key) else {
                return err("slot, item and key required");
            };
            if !(1..=5).contains(&slot) {
                return err("slot out of range");
            }
            let store = app.state::<ContentStore>();
            match tauri::async_runtime::block_on(commands::show_item(
                app,
                mgr.inner(),
                store.inner(),
                service.inner(),
                slot,
                &item_id,
                &key,
            )) {
                Ok(()) => ok(),
                Err(e) => err(&e),
            }
        }
        "respond" => {
            let Some(id) = cmd.id else { return err("id required") };
            let show = cmd.value.and_then(|v| v.as_bool()).unwrap_or(true);
            if show {
                // Project onto the ACTIVE display, like the desktop SHOW.
                let slot = mgr.active_display();
                let suggestion = service
                    .pending_suggestions()
                    .into_iter()
                    .find(|s| s.id == id);
                let Some(s) = suggestion else { return err("suggestion not found") };
                let store = app.state::<ContentStore>();
                let result = tauri::async_runtime::block_on(commands::project_suggestion(
                    app,
                    mgr.inner(),
                    store.inner(),
                    service.inner(),
                    slot,
                    &s,
                ));
                if let Err(e) = result {
                    return err(&e);
                }
            }
            if let Some(updated) =
                service.resolve_suggestion(&id, if show { "shown" } else { "ignored" })
            {
                commands::emit_suggestion(app, service.inner(), updated);
                ok()
            } else {
                err("suggestion not found")
            }
        }
        "notify" => {
            let Some(slot) = cmd.slot else { return err("slot required") };
            let text = cmd.text.unwrap_or_default();
            if !(1..=5).contains(&slot) {
                return err("slot out of range");
            }
            // Empty text hides the current announcement.
            announce(
                app,
                NotifyPayload {
                    slot,
                    id: commands::notify_id(),
                    text: text.trim().to_string(),
                    duration_ms: cmd.duration_ms.unwrap_or(30_000),
                },
            );
            ok()
        }
        "removePhone" => {
            let Some(id) = cmd.phone else { return err("phone required") };
            if app.state::<CompanionHandle>().remove_phone(id) {
                ok()
            } else {
                err("that phone has already left")
            }
        }
        "removeViewers" => {
            app.state::<CompanionHandle>().remove_viewers();
            ok()
        }
        _ => err(&format!("unknown action: {}", cmd.action)),
    }
}

fn ok() -> String {
    r#"{"ok":true}"#.into()
}
fn err(msg: &str) -> String {
    serde_json::json!({ "ok": false, "error": msg }).to_string()
}

#[cfg(test)]
mod tests {
    use super::{is_font, session_token};

    #[test]
    fn only_fonts_can_be_asked_for() {
        assert!(is_font("/fonts/CharisSIL-Regular.ttf"));
        for p in ["/fonts/", "/fonts/Nope.ttf", "/fonts/../index.html", "/fonts/NotoSans-OFL.txt", "/index.html"] {
            assert!(!is_font(p), "{p}");
        }
    }

    #[test]
    fn reads_only_its_own_cookie() {
        assert_eq!(session_token("bl_session=abc"), "abc");
        assert_eq!(session_token("x=1; bl_session=abc; y=2"), "abc");
        assert_eq!(session_token("xbl_session=abc"), "");
        assert_eq!(session_token(""), "");
    }
}
