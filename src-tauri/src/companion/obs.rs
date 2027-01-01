//! The OBS link: a see-through page with the verse or song on a display, to
//! lay over the camera in OBS or a similar program on this PC. It listens
//! only on this PC (127.0.0.1), so it needs no PIN and no firewall rule, and
//! keeps its address, so a scene made once goes on working.

use super::{is_font, respond, respond_font, respond_image, respond_json, respond_state, version_of};
use super::{err, viewed_slot, viewer_snapshot, FONTS_CSS, HOLD};
use crate::content::ContentStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const SETTING: &str = "obs_link";
/// Away from the ports of the phone server.
const PORTS: [u16; 3] = [8795, 8796, 8797];
const TICK: Duration = Duration::from_millis(40);
/// A page asks again at least every HOLD; silent for longer, it is gone.
const GONE: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// A strip along the bottom, under the person speaking.
    Bottom,
    /// The whole picture, as on the projector.
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObsSettings {
    pub on: bool,
    /// 1-5, or 0 = the active display.
    pub slot: u8,
    pub layout: Layout,
}

impl Default for ObsSettings {
    fn default() -> Self {
        Self { on: false, slot: 0, layout: Layout::Bottom }
    }
}

#[derive(Default)]
pub struct ObsLink {
    settings: Mutex<ObsSettings>,
    /// Set once the page is being served, which then goes on until the app
    /// closes; while the link is off it shows nothing.
    port: Mutex<Option<u16>>,
    last_asked: Mutex<Option<Instant>>,
}

#[derive(Serialize)]
pub struct ObsStatus {
    #[serde(flatten)]
    settings: ObsSettings,
    url: Option<String>,
    /// A program has the page open.
    connected: bool,
}

impl ObsLink {
    pub fn status(&self) -> ObsStatus {
        let settings = *self.settings.lock();
        let port = self.port.lock().filter(|_| settings.on);
        ObsStatus {
            settings,
            url: port.map(|p| format!("http://127.0.0.1:{p}/")),
            connected: settings.on && self.last_asked.lock().is_some_and(|t| t.elapsed() < GONE),
        }
    }
}

/// Start with the app if the link was left on.
pub fn load(app: &AppHandle, store: &ContentStore) {
    let saved = store.get_setting(SETTING).ok().flatten().and_then(|s| serde_json::from_str::<ObsSettings>(&s).ok());
    let Some(settings) = saved.filter(|s| s.slot <= 5) else { return };
    *app.state::<ObsLink>().settings.lock() = settings;
    if settings.on {
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = serve(&app) {
                eprintln!("[obs] {e}");
            }
        });
    }
}

pub fn set(app: &AppHandle, store: &ContentStore, settings: ObsSettings) -> Result<ObsStatus, String> {
    if settings.slot > 5 {
        return Err("slot must be 0-5".into());
    }
    if settings.on {
        serve(app)?;
    }
    let json = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    store.set_setting(SETTING, &json).map_err(|e| e.to_string())?;
    let link = app.state::<ObsLink>();
    *link.settings.lock() = settings;
    Ok(link.status())
}

fn bind() -> Option<(tiny_http::Server, u16)> {
    // The usual port can stay busy for a moment after the app restarts, and
    // another one would break the link saved in OBS.
    for _ in 0..25 {
        if let Ok(s) = tiny_http::Server::http(("127.0.0.1", PORTS[0])) {
            return Some((s, PORTS[0]));
        }
        std::thread::sleep(TICK);
    }
    PORTS[1..].iter().find_map(|p| tiny_http::Server::http(("127.0.0.1", *p)).ok().map(|s| (s, *p)))
}

/// Serve the page, unless it is being served already.
fn serve(app: &AppHandle) -> Result<(), String> {
    let link = app.state::<ObsLink>();
    let mut port = link.port.lock();
    if port.is_some() {
        return Ok(());
    }
    let (http, p) = bind().ok_or("The OBS link could not start: ports 8795-8797 are in use on this PC.")?;
    *port = Some(p);
    let app = app.clone();
    std::thread::spawn(move || {
        run(&app, &http);
        // The next time it is turned on, it starts afresh.
        *app.state::<ObsLink>().port.lock() = None;
    });
    Ok(())
}

/// One thread is enough for a few pages: requests that wait for news are put
/// aside, and answered when there is some.
fn run(app: &AppHandle, http: &tiny_http::Server) {
    let mut held: Vec<(tiny_http::Request, String, Instant)> = Vec::new();
    loop {
        let mut next = http.recv_timeout(TICK);
        loop {
            match next {
                Ok(Some(request)) => {
                    if let Some(waiting) = handle(app, request) {
                        held.push(waiting);
                    }
                }
                Ok(None) => break,
                Err(e) => return eprintln!("[obs] stopped: {e}"),
            }
            next = http.try_recv();
        }
        if held.is_empty() {
            continue;
        }
        let json = snapshot(app);
        let version = version_of(&json);
        let (ready, rest) = held.into_iter().partition(|(_, seen, since)| *seen != version || since.elapsed() >= HOLD);
        held = rest;
        for (request, seen, _) in ready {
            if seen != version {
                respond_state(request, json.clone(), &version);
            } else {
                let _ = request.respond(tiny_http::Response::empty(204));
            }
        }
    }
}

/// What the page shows now. Announcements stay in the room: they are for the
/// people there, not for everyone watching the stream.
fn snapshot(app: &AppHandle) -> String {
    let settings = *app.state::<ObsLink>().settings.lock();
    if !settings.on {
        return r#"{"ok":true,"blank":true}"#.into();
    }
    let mut view = viewer_snapshot(app, viewed_slot(app, settings.slot), None);
    view["layout"] = serde_json::json!(settings.layout);
    view.to_string()
}

/// Only pages opened with this PC's own address; a website cannot point a
/// name of its own here and read along.
fn is_local(host: &str) -> bool {
    matches!(host.split(':').next(), Some("127.0.0.1" | "localhost"))
}

/// Answers a request, or gives it back with the version it has seen when
/// there is nothing new yet.
fn handle(app: &AppHandle, request: tiny_http::Request) -> Option<(tiny_http::Request, String, Instant)> {
    if *request.method() != tiny_http::Method::Get || !is_local(&super::header_value(&request, "Host")) {
        respond_json(request, 403, err("not allowed"));
        return None;
    }
    let link = app.state::<ObsLink>();
    let settings = *link.settings.lock();
    let (path, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
    let (path, seen) = (path.to_string(), query.strip_prefix("seen=").unwrap_or("").to_string());
    match path.as_str() {
        "/" => respond(request, 200, "text/html; charset=utf-8", include_str!("obs.html").into(), None),
        "/view" => {
            *link.last_asked.lock() = Some(Instant::now());
            let json = snapshot(app);
            let version = version_of(&json);
            if seen == version {
                return Some((request, seen, Instant::now()));
            }
            respond_state(request, json, &version);
        }
        "/img/content" if settings.on => respond_image(request, app, viewed_slot(app, settings.slot), false),
        "/fonts.css" => respond(request, 200, "text/css; charset=utf-8", FONTS_CSS.into(), None),
        p if is_font(p) => respond_font(request, app, path),
        _ => respond_json(request, 404, err("not found")),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_pc_may_ask() {
        assert!(is_local("127.0.0.1:8795") && is_local("localhost:8795"));
        assert!(!is_local("evil.example:8795") && !is_local("127.0.0.1.evil.example") && !is_local(""));
    }

    #[test]
    fn settings_are_read_back() {
        let s = ObsSettings { on: true, slot: 3, layout: Layout::Full };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"on":true,"slot":3,"layout":"full"}"#);
        assert_eq!(serde_json::from_str::<ObsSettings>(&json).unwrap(), s);
    }
}
