//! Online listening for Twi, off unless the operator turns it on.
//!
//! The local engine understands English only. When this is on, each finished
//! sentence is also sent to Google's Gemini, which writes down what was said
//! in Twi or English and names the Bible passage. Only the reference is used:
//! the verse itself always comes from the app's own library. English listening
//! goes on by itself on this PC, with or without the internet.

use crate::intelligence::Passage;
use base64::Engine;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MODEL: &str = "gemini-helium";
/// Shorter sounds hold no reference and only cost money.
const MIN_SAMPLES: usize = 16_000;
/// Sentences on their way at once. On a slow connection new ones are dropped
/// rather than queued: a verse from a minute ago is of no use.
const MAX_WAITING: usize = 3;

const INSTRUCTIONS: &str = "You hear a few seconds of a church service in Ghana. The speaker uses \
Twi (Asante, Akuapem or Fante), English, or both in one sentence. Return JSON.\n\
text: what was said, word for word, in the language it was said in. Do not translate. Empty if \
there is no clear speech.\n\
passages: the Bible passages the speaker names (how = named) or reads or quotes (how = quoted). \
Twi names look like: Yohane ti 3 nkyekyɛmu 16 (John 3:16), Dwom 23 (Psalms 23), Adiyisɛm \
(Revelation). Numbers may be said in Twi or English. Give the book's English name, for example \
\"1 Corinthians\". Use verse 0 when only a chapter is named, and verse_end 0 when it is one verse. \
Leave passages empty unless you are confident: a wrong passage is worse than none, and a Bible \
name or everyday religious talk is not a passage.";

fn base_url() -> String {
    // Checks use a stand-in for Google; the released app never looks at this.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("BL_ONLINE_URL") {
        return url;
    }
    "https://generativelanguage.googleapis.com/v1beta".into()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    BadKey,
    Limit,
    NoConnection,
    Other(String),
}

impl Problem {
    pub fn message(&self) -> String {
        match self {
            Problem::BadKey => "Google did not accept the key. Check it in Settings.".into(),
            Problem::Limit => "Google's limit for this key is reached. Trying again in a minute.".into(),
            Problem::NoConnection => "Google cannot be reached. Check the internet connection.".into(),
            Problem::Other(m) => format!("Google answered with a problem: {m}"),
        }
    }

    /// How long to send nothing after this.
    fn pause(&self) -> Duration {
        Duration::from_secs(match self {
            Problem::BadKey => 24 * 3600, // until the key is changed
            Problem::Limit => 60,
            Problem::NoConnection => 5,
            Problem::Other(_) => 10,
        })
    }
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct Heard {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub passages: Vec<Passage>,
}

// ---- The key ---------------------------------------------------------------

/// Kept apart from the other settings so that it never ends up in a backup.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    /// Encrypted by Windows for this user on this PC.
    key: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub has_key: bool,
    pub problem: Option<String>,
}

#[derive(Default)]
struct Trouble {
    message: Option<String>,
    until: Option<Instant>,
}

pub struct Online {
    file: PathBuf,
    /// Whether it is on, and the key. Never sent to a page.
    now: Mutex<(bool, Option<String>)>,
    trouble: Mutex<Trouble>,
    waiting: AtomicUsize,
}

impl Online {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("online-listening.json");
        let saved: Saved = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let key = saved.key.and_then(|k| {
            let raw = base64::engine::general_purpose::STANDARD.decode(k).ok()?;
            String::from_utf8(protect(&raw, false)?).ok()
        });
        Self {
            file,
            now: Mutex::new((saved.enabled && key.is_some(), key)),
            trouble: Mutex::default(),
            waiting: AtomicUsize::new(0),
        }
    }

    pub fn status(&self) -> Status {
        let now = self.now.lock();
        Status {
            enabled: now.0,
            has_key: now.1.is_some(),
            problem: self.trouble.lock().message.clone().filter(|_| now.0),
        }
    }

    fn save(&self, enabled: bool, key: Option<String>) -> Result<(), String> {
        let stored = match &key {
            Some(k) => Some(
                protect(k.as_bytes(), true)
                    .map(|b| base64::engine::general_purpose::STANDARD.encode(b))
                    .ok_or("Windows could not store the key safely, so it was not saved.")?,
            ),
            None => None,
        };
        let json = serde_json::to_vec(&Saved { enabled, key: stored }).map_err(|e| e.to_string())?;
        std::fs::write(&self.file, json).map_err(|e| e.to_string())?;
        *self.now.lock() = (enabled, key);
        *self.trouble.lock() = Trouble::default();
        Ok(())
    }

    pub fn set_enabled(&self, on: bool) -> Result<(), String> {
        let key = self.now.lock().1.clone();
        if on && key.is_none() {
            return Err("Save a Gemini key first.".into());
        }
        self.save(on, key)
    }

    /// Asks Google whether the key works, then keeps it. Turns nothing on.
    pub fn save_key(&self, key: &str) -> Result<(), String> {
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err("That does not look like a Gemini key.".into());
        }
        check_key(key).map_err(|p| match p {
            Problem::BadKey => "Google did not accept this key. Copy it again and try once more.".into(),
            p => format!("The key was not saved. {}", p.message()),
        })?;
        let enabled = self.now.lock().0;
        self.save(enabled, Some(key.into()))
    }

    pub fn remove_key(&self) -> Result<(), String> {
        self.save(false, None)
    }

    /// Hears one finished sentence. None when it is off, paused or too busy.
    /// The flag says whether what `status` reports has changed.
    pub fn hear(&self, samples: &[f32]) -> Option<(Result<Heard, Problem>, bool)> {
        let key = {
            let now = self.now.lock();
            now.1.clone().filter(|_| now.0)?
        };
        if samples.len() < MIN_SAMPLES
            || self.trouble.lock().until.is_some_and(|t| Instant::now() < t)
        {
            return None;
        }
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= MAX_WAITING {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        let result = ask(&key, samples);
        self.waiting.fetch_sub(1, Ordering::SeqCst);

        // Turned off, or the key changed, while Google was answering.
        let now = self.now.lock();
        if !now.0 || now.1.as_deref() != Some(&key) {
            return None;
        }
        let mut trouble = self.trouble.lock();
        let before = trouble.message.take();
        *trouble = match &result {
            Ok(_) => Trouble::default(),
            Err(p) => Trouble { message: Some(p.message()), until: Some(Instant::now() + p.pause()) },
        };
        let changed = before != trouble.message;
        drop((trouble, now));
        Some((result, changed))
    }
}

#[cfg(windows)]
fn protect(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(i: *const Blob, d: *const u16, e: *const Blob, r: *const c_void, p: *const c_void, f: u32, o: *mut Blob) -> i32;
        fn CryptUnprotectData(i: *const Blob, d: *mut *mut u16, e: *const Blob, r: *const c_void, p: *const c_void, f: u32, o: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(p: *mut c_void) -> *mut c_void;
    }
    const NO_PROMPT: u32 = 1;
    use std::ptr::{null, null_mut};
    let input = Blob { len: data.len() as u32, data: data.as_ptr() as *mut u8 };
    let mut out = Blob { len: 0, data: null_mut() };
    // Windows only reads the input and allocates the output, which is copied
    // and given back here.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), NO_PROMPT, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), NO_PROMPT, &mut out)
        };
        if ok == 0 || out.data.is_null() {
            return None;
        }
        let copy = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
        LocalFree(out.data as *mut c_void);
        Some(copy)
    }
}

#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

// ---- Google ----------------------------------------------------------------

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(6)))
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into()
    })
}

fn read(answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Problem> {
    let mut answer = answer.map_err(|_| Problem::NoConnection)?;
    let status = answer.status().as_u16();
    let body = answer.body_mut().read_to_string().map_err(|_| Problem::NoConnection)?;
    let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if status == 200 {
        return Ok(body);
    }
    // Errors come as an object, or as a list holding one.
    let error = body.get(0).unwrap_or(&body)["error"].clone();
    if status == 401 || error.to_string().contains("API_KEY_INVALID") {
        return Err(Problem::BadKey);
    }
    if status == 429 {
        return Err(Problem::Limit);
    }
    let said: String = error["message"].as_str().unwrap_or("no reason given").chars().take(160).collect();
    Err(Problem::Other(format!("{said} ({status})")))
}

fn check_key(key: &str) -> Result<(), Problem> {
    let url = format!("{}/models/{MODEL}", base_url());
    read(agent().get(&url).header("x-goog-api-key", key).call()).map(|_| ())
}

fn ask(key: &str, samples: &[f32]) -> Result<Heard, Problem> {
    let request = json!({
        "model": MODEL,
        "store": false,
        "system_instruction": INSTRUCTIONS,
        "input": [{
            "type": "audio",
            "mime_type": "audio/wav",
            "data": base64::engine::general_purpose::STANDARD.encode(wav(samples)),
        }],
        "generation_config": { "thinking_level": "minimal", "max_output_tokens": 1000 },
        "response_format": {
            "type": "text",
            "mime_type": "application/json",
            "schema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "passages": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "book": { "type": "string" },
                                "chapter": { "type": "integer" },
                                "verse": { "type": "integer" },
                                "verse_end": { "type": "integer" },
                                "how": { "type": "string", "enum": ["named", "quoted"] }
                            },
                            "required": ["book", "chapter", "verse", "verse_end", "how"]
                        }
                    }
                },
                "required": ["text", "passages"]
            }
        }
    });
    let answer = read(
        agent()
            .post(format!("{}/interactions", base_url()))
            .header("x-goog-api-key", key)
            .header("Content-Type", "application/json")
            .header("Api-Revision", "2026-05-20")
            .send(request.to_string()),
    )?;
    let written: String = answer["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["type"] == "model_output")
        .flat_map(|s| s["content"].as_array().into_iter().flatten())
        .filter_map(|c| c["text"].as_str())
        .collect();
    serde_json::from_str(&written).map_err(|_| Problem::Other("the answer could not be read".into()))
}

/// 16 kHz mono 16-bit, as the speech detector delivers it.
fn wav(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(16_000u32.to_le_bytes());
    out.extend(32_000u32.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bl-online-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Off to begin with, never on without a key, and the key is unreadable
    /// in the file it is kept in.
    #[test]
    fn off_by_default_and_the_key_is_kept_safe() {
        let dir = folder("key");
        let online = Online::load(&dir);
        assert!(!online.status().enabled && !online.status().has_key);
        assert!(online.set_enabled(true).is_err(), "no key yet");
        assert!(online.hear(&[0.1; 32_000]).is_none(), "nothing is sent while off");

        online.save(false, Some("test-key-123".into())).unwrap();
        assert!(online.hear(&[0.1; 32_000]).is_none(), "a key alone sends nothing");
        online.set_enabled(true).unwrap();
        let file = std::fs::read_to_string(dir.join("online-listening.json")).unwrap();
        assert!(!file.contains("test-key"), "{file}");

        let again = Online::load(&dir);
        assert!(again.status().enabled && again.status().has_key);
        assert_eq!(again.now.lock().1.as_deref(), Some("test-key-123"));
        again.remove_key().unwrap();
        let gone = Online::load(&dir).status();
        assert!(!gone.enabled && !gone.has_key);
    }

    /// Everything Google may answer, from a stand-in on this PC.
    #[test]
    fn answers_and_problems() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        std::env::set_var("BL_ONLINE_URL", format!("http://{}", server.server_addr()));
        let said = json!({
            "text": "Yohane ti mmiɛnsa nkyekyɛmu dunsia",
            "passages": [{ "book": "John", "chapter": 3, "verse": 16, "verse_end": 0, "how": "named" }]
        });
        let good = json!({ "status": "completed", "steps": [
            { "type": "thought", "signature": "x" },
            { "type": "model_output", "content": [{ "type": "text", "text": said.to_string() }] }
        ]});
        let bad_key = json!([{ "error": { "message": "API key not valid.",
            "details": [{ "reason": "API_KEY_INVALID" }] } }]);
        let answers = [
            (200, good),
            (400, bad_key),
            (429, json!({ "error": { "message": "quota" } })),
            (500, json!({ "error": { "message": "broken" } })),
            (200, json!({ "steps": [] })),
        ];
        let asked = std::thread::spawn(move || {
            let mut first = Value::Null;
            for (status, body) in answers {
                let mut r = server.recv().unwrap();
                assert!(!r.url().contains("test-key"), "the key never goes in an address");
                assert!(r.headers().iter().any(|h| h.field.equiv("x-goog-api-key") && h.value == "test-key"));
                let mut sent = String::new();
                r.as_reader().read_to_string(&mut sent).unwrap();
                if first.is_null() {
                    first = serde_json::from_str(&sent).unwrap();
                }
                r.respond(tiny_http::Response::from_string(body.to_string()).with_status_code(status)).unwrap();
            }
            first
        });

        let online = Online::load(&folder("answers"));
        online.save(true, Some("test-key".into())).unwrap();
        let samples = [0.5f32; 16_000];
        let (heard, changed) = online.hear(&samples).unwrap();
        let heard = heard.unwrap();
        assert!(!changed && heard.text.contains("nkyekyɛmu"));
        assert_eq!((heard.passages[0].book.as_str(), heard.passages[0].verse), ("John", 16));

        assert_eq!(online.hear(&samples).unwrap(), (Err(Problem::BadKey), true));
        assert!(online.status().problem.is_some());
        assert!(online.hear(&samples).is_none(), "nothing more is sent with a refused key");
        online.set_enabled(true).unwrap(); // clears it
        assert!(online.status().problem.is_none());
        assert_eq!(online.hear(&samples).unwrap().0, Err(Problem::Limit));
        online.set_enabled(true).unwrap();
        assert!(matches!(online.hear(&samples).unwrap().0, Err(Problem::Other(m)) if m.contains("broken")));
        online.set_enabled(true).unwrap();
        assert!(matches!(online.hear(&samples).unwrap().0, Err(Problem::Other(_))));

        let sent = asked.join().unwrap(); // the stand-in is gone now
        assert_eq!(sent["store"], false);
        let audio = base64::engine::general_purpose::STANDARD
            .decode(sent["input"][0]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!((&audio[..4], audio.len()), (&b"RIFF"[..], 44 + 32_000));
        online.set_enabled(true).unwrap();
        assert_eq!(online.hear(&samples).unwrap().0, Err(Problem::NoConnection));
    }

    /// Reaches the real Google with a made-up key: proves the address and the
    /// secure connection work. Needs the internet.
    #[test]
    #[ignore]
    fn google_answers() {
        assert_eq!(check_key("not-a-real-key"), Err(Problem::BadKey));
        assert!(matches!(ask("not-a-real-key", &[0.0; 16_000]), Err(Problem::BadKey)));
    }
}
