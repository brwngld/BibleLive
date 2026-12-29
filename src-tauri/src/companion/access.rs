//! Who may use the phone server: two PINs, two roles, revocable sessions.
//!
//! The PIN a phone enters decides its role: the admin PIN opens the remote
//! control, the viewer PIN opens a watch-only screen. A login yields a random
//! session token (kept in an HttpOnly cookie), so the PIN never appears in a
//! link and an admin can remove a single phone at any time.

use serde::Serialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

const MAX_FAILS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);
const SESSION_IDLE: Duration = Duration::from_secs(12 * 3600);
/// Phones ask again at least every 8 seconds (see HOLD in mod.rs).
const ONLINE_WINDOW: Duration = Duration::from_secs(15);
const MAX_SESSIONS: usize = 500;

pub const ADMIN_PIN_LEN: usize = 6;
pub const VIEWER_PIN_LEN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Viewer,
}

struct Session {
    id: u64,
    token: String,
    role: Role,
    name: String,
    device: &'static str,
    last_seen: Instant,
}

/// One signed-in phone, as shown to admins (never includes the token).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Phone {
    pub id: u64,
    pub role: Role,
    pub name: String,
    pub device: &'static str,
    pub online: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoginError {
    WrongPin,
    LockedOut,
    Full,
}

#[derive(Default)]
pub struct Access {
    admin_pin: String,
    viewer_pin: String,
    sessions: Vec<Session>,
    fails: HashMap<IpAddr, (u32, Instant)>,
    next_id: u64,
}

impl Access {
    /// Set the PINs in force. Everyone signed in is signed out.
    pub fn reset(&mut self, admin_pin: String, viewer_pin: String) {
        self.admin_pin = admin_pin;
        self.viewer_pin = viewer_pin;
        self.sessions.clear();
        self.fails.clear();
    }

    pub fn login(
        &mut self,
        ip: IpAddr,
        pin: &str,
        name: &str,
        user_agent: &str,
        now: Instant,
    ) -> Result<String, LoginError> {
        self.fails.retain(|_, (_, at)| now.duration_since(*at) < LOCKOUT);
        if self.fails.get(&ip).is_some_and(|(n, _)| *n >= MAX_FAILS) {
            return Err(LoginError::LockedOut);
        }
        let pin = pin.trim();
        let role = if !self.admin_pin.is_empty() && pin == self.admin_pin {
            Role::Admin
        } else if !self.viewer_pin.is_empty() && pin == self.viewer_pin {
            Role::Viewer
        } else {
            let f = self.fails.entry(ip).or_insert((0, now));
            *f = (f.0 + 1, now);
            return Err(LoginError::WrongPin);
        };
        self.fails.remove(&ip);
        self.sessions
            .retain(|s| now.duration_since(s.last_seen) < SESSION_IDLE);
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(LoginError::Full);
        }
        self.next_id += 1;
        let token = random_token();
        self.sessions.push(Session {
            id: self.next_id,
            token: token.clone(),
            role,
            name: clean_name(name),
            device: device_of(user_agent),
            last_seen: now,
        });
        Ok(token)
    }

    /// The role behind a token, marking the phone as seen. None = signed out.
    pub fn check(&mut self, token: &str, now: Instant) -> Option<Role> {
        let s = self.sessions.iter_mut().find(|s| s.token == token)?;
        if now.duration_since(s.last_seen) >= SESSION_IDLE {
            return None;
        }
        s.last_seen = now;
        Some(s.role)
    }

    /// Role of a signed-in phone, without counting as a sign of life.
    pub fn role_of(&self, token: &str) -> Option<Role> {
        self.sessions.iter().find(|s| s.token == token).map(|s| s.role)
    }

    pub fn logout(&mut self, token: &str) {
        self.sessions.retain(|s| s.token != token);
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.sessions.len();
        self.sessions.retain(|s| s.id != id);
        self.sessions.len() < before
    }

    pub fn remove_viewers(&mut self) {
        self.sessions.retain(|s| s.role != Role::Viewer);
    }

    pub fn phones(&self, now: Instant) -> Vec<Phone> {
        self.sessions
            .iter()
            .filter(|s| now.duration_since(s.last_seen) < SESSION_IDLE)
            .map(|s| Phone {
                id: s.id,
                role: s.role,
                name: s.name.clone(),
                device: s.device,
                online: now.duration_since(s.last_seen) < ONLINE_WINDOW,
            })
            .collect()
    }
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("system random source");
    b
}

fn random_token() -> String {
    random_bytes::<24>().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn random_pin(len: usize) -> String {
    let n = u64::from_le_bytes(random_bytes::<8>()) % 10u64.pow(len as u32);
    format!("{n:0len$}")
}

fn clean_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(30).collect();
    let n = n.trim();
    if n.is_empty() { "Guest".into() } else { n.into() }
}

fn device_of(ua: &str) -> &'static str {
    ["iPhone", "iPad", "Android", "Windows", "Macintosh"]
        .into_iter()
        .find(|d| ua.contains(d))
        .unwrap_or("Browser")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access() -> Access {
        let mut a = Access::default();
        a.reset("123456".into(), "1234".into());
        a
    }
    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, n])
    }

    #[test]
    fn pin_decides_role() {
        let (mut a, now) = (access(), Instant::now());
        let admin = a.login(ip(1), "123456", "Ama", "iPhone", now).unwrap();
        let viewer = a.login(ip(2), " 1234 ", "", "Android", now).unwrap();
        assert_ne!(admin, viewer);
        assert_eq!(a.check(&admin, now), Some(Role::Admin));
        assert_eq!(a.check(&viewer, now), Some(Role::Viewer));
        assert_eq!(a.check("", now), None);
        assert_eq!(a.login(ip(3), "12345", "", "", now), Err(LoginError::WrongPin));
        assert_eq!(a.phones(now)[1].name, "Guest");
    }

    /// Before PINs are set, an empty PIN must not open anything.
    #[test]
    fn empty_pin_never_matches() {
        let mut a = Access::default();
        assert_eq!(a.login(ip(1), "", "", "", Instant::now()), Err(LoginError::WrongPin));
    }

    #[test]
    fn guessing_is_locked_out_per_phone() {
        let (mut a, now) = (access(), Instant::now());
        for _ in 0..MAX_FAILS {
            assert_eq!(a.login(ip(1), "0000", "", "", now), Err(LoginError::WrongPin));
        }
        assert_eq!(a.login(ip(1), "1234", "", "", now), Err(LoginError::LockedOut));
        assert!(a.login(ip(2), "1234", "", "", now).is_ok(), "others unaffected");
        assert!(a.login(ip(1), "1234", "", "", now + LOCKOUT).is_ok(), "lock expires");
    }

    #[test]
    fn removing_access_ends_the_session() {
        let (mut a, now) = (access(), Instant::now());
        let admin = a.login(ip(1), "123456", "", "", now).unwrap();
        let v1 = a.login(ip(2), "1234", "", "", now).unwrap();
        let v2 = a.login(ip(3), "1234", "", "", now).unwrap();
        let id = a.phones(now)[1].id;
        assert!(a.remove(id));
        assert_eq!(a.check(&v1, now), None);
        assert_eq!(a.check(&v2, now), Some(Role::Viewer));
        a.remove_viewers();
        assert_eq!(a.check(&v2, now), None);
        assert_eq!(a.check(&admin, now), Some(Role::Admin));
        a.reset("654321".into(), "4321".into());
        assert_eq!(a.check(&admin, now), None);
    }

    #[test]
    fn pins_have_fixed_length() {
        for _ in 0..50 {
            assert_eq!(random_pin(ADMIN_PIN_LEN).len(), ADMIN_PIN_LEN);
            assert_eq!(random_pin(VIEWER_PIN_LEN).len(), VIEWER_PIN_LEN);
        }
    }
}
