//! Display Engine — five independent Display Slots.
//!
//! The application manages Display Slots 1–5, each mappable to any OS
//! monitor, each independently controllable (AUTO / MANUAL / LOCK), each
//! with its own content (scripture, lyrics, image, video, blank). Output
//! windows are fullscreen Tauri webviews ("display-1" … "display-5") that
//! render whatever the slot holds.
//!
//! Resilience rules: if the target monitor is missing, the output falls
//! back to the primary monitor and the slot is marked degraded; closing or
//! losing an output never touches the slot's content, so the service keeps
//! running and the slot re-attaches when the output is reopened.

use crate::content::model::LabeledSection;
use crate::content::quotes::without_lone_quotes;
use crate::content::ContentStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

const SLOT_COUNT: usize = 5;
const PROFILES_KEY: &str = "display_profiles";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    Auto,
    Manual,
    Lock,
}

impl DisplayMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            DisplayMode::Auto => "auto",
            DisplayMode::Manual => "manual",
            DisplayMode::Lock => "lock",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderKind {
    Scripture,
    Lyrics,
    /// Custom slides — rendered like scripture but stepped line by line.
    Slide,
}

/// Per-slot display typography and colors. `font_size` is in vw units
/// (percentage of the output screen width) for resolution independence.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotStyle {
    pub font_family: String,
    pub font_size: f32,
    pub text_color: String,
    pub bg_color: String,
    /// Optional background image (absolute file path) rendered behind the
    /// text — the base of the theme system. Falls back to `bg_color`.
    #[serde(default)]
    pub bg_image: Option<String>,
    /// Text block alignment on the output screen: "center" | "left".
    #[serde(default = "default_align")]
    pub align: String,
    /// Soft shadow behind the text for legibility over busy images.
    #[serde(default = "default_text_shadow")]
    pub text_shadow: bool,
    /// Transition when the content changes: "none" | "fade" | "slide".
    #[serde(default = "default_transition")]
    pub transition: String,
}

fn default_align() -> String {
    "center".into()
}

fn default_text_shadow() -> bool {
    true
}

fn default_transition() -> String {
    "none".into()
}

impl Default for SlotStyle {
    fn default() -> Self {
        Self {
            font_family: "Georgia, 'Times New Roman', serif".into(),
            font_size: 6.5,
            text_color: "#ffffff".into(),
            bg_color: "#000000".into(),
            bg_image: None,
            align: default_align(),
            text_shadow: true,
            transition: default_transition(),
        }
    }
}

impl SlotStyle {
    pub fn validate(&mut self) {
        if self.font_family.trim().is_empty() {
            self.font_family = "Georgia, 'Times New Roman', serif".into();
        }
        self.font_size = self.font_size.clamp(2.0, 15.0);
        if !valid_hex_color(&self.text_color) {
            self.text_color = "#ffffff".into();
        }
        if !valid_hex_color(&self.bg_color) {
            self.bg_color = "#000000".into();
        }
        if self.align != "left" {
            self.align = "center".into();
        }
        if self.transition != "fade" && self.transition != "slide" {
            self.transition = "none".into();
        }
        self.bg_image = self
            .bg_image
            .take()
            .filter(|p| !p.trim().is_empty());
    }
}

fn valid_hex_color(s: &str) -> bool {
    let t = s.trim();
    (t.len() == 7 || t.len() == 4)
        && t.starts_with('#')
        && t[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

/// What a slot is currently holding (internal).
#[derive(Clone)]
pub struct SectionedContent {
    item_id: String,
    kind: RenderKind,
    title: String,
    sections: Vec<LabeledSection>,
    index: usize,
    /// How many lines of the current section are revealed. `usize::MAX`
    /// means all (scripture, lyrics). Slides start at 1 and grow with
    /// Next — the line-by-line reveal.
    reveal: usize,
    /// A line of the group on screen, when lyrics are shown a few lines at a
    /// time (`SlotState::lyric_lines`).
    line: usize,
    /// Writer, owner and licence, for a song that is not free to use.
    credit: Option<String>,
}

/// Divide a part of `len` lines into groups of at most `at_once` (0 = all
/// together), as (first line, line after the last). A single last line is not
/// left alone when the group before it can spare one.
fn line_groups(len: usize, at_once: usize) -> Vec<(usize, usize)> {
    if at_once == 0 || len <= at_once {
        return vec![(0, len)];
    }
    let mut groups: Vec<(usize, usize)> =
        (0..len).step_by(at_once).map(|from| (from, (from + at_once).min(len))).collect();
    if at_once > 2 && len % at_once == 1 {
        let last = groups.len() - 1;
        groups[last - 1].1 -= 1;
        groups[last].0 -= 1;
    }
    groups
}

/// The key of a part without the "~2" that marks it sung again.
fn part_key(key: &str) -> &str {
    key.split_once('~').map_or(key, |(k, _)| k)
}

impl SectionedContent {
    pub fn new(item_id: String, kind: RenderKind, title: String, sections: Vec<LabeledSection>) -> Self {
        Self { item_id, kind, title, sections, index: 0, reveal: usize::MAX, line: 0, credit: None }
    }

    pub fn with_index(item_id: String, kind: RenderKind, title: String, sections: Vec<LabeledSection>, index: usize) -> Self {
        Self { item_id, kind, title, sections, index, reveal: usize::MAX, line: 0, credit: None }
    }

    /// Slides start showing only the first line of the section.
    pub fn revealing_first_line(mut self) -> Self {
        self.reveal = 1;
        self
    }

    pub fn credited(mut self, credit: Option<String>) -> Self {
        self.credit = credit;
        self
    }

    pub fn current_key(&self) -> Option<&str> {
        self.sections
            .get(self.index.min(self.sections.len().saturating_sub(1)))
            .map(|s| s.key.as_str())
    }

    /// A verse is shown without quotation marks that only make sense beside
    /// the verses around it.
    fn as_shown(&self, lines: &[String]) -> Vec<String> {
        if self.kind == RenderKind::Scripture { without_lone_quotes(lines) } else { lines.to_vec() }
    }

    /// The line groups of a section and which of them holds `line`.
    fn groups(&self, index: usize, at_once: usize) -> (Vec<(usize, usize)>, usize) {
        let at_once = if self.kind == RenderKind::Lyrics { at_once } else { 0 };
        let groups = line_groups(self.sections[index].lines.len(), at_once);
        let current = groups.iter().rposition(|g| g.0 <= self.line).unwrap_or(0);
        (groups, current)
    }

    /// Jump to the section with this key (verse keys are identical across
    /// translations, so this keeps a paired version in lockstep). Returns
    /// false when the key is absent — index is left where it was.
    pub fn seek_key(&mut self, key: &str) -> bool {
        match self.sections.iter().position(|s| s.key == key) {
            Some(i) => {
                self.index = i;
                true
            }
            None => false,
        }
    }
}

#[derive(Clone)]
enum SlotContent {
    Sections(SectionedContent),
    Media {
        title: String,
        image_path: Option<String>,
        video_path: Option<String>,
    },
}

/// The second Bible column of a paired two-version display.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairEvent {
    pub version: String,
    pub label: String,
    pub lines: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub verses: Vec<String>,
}

/// Payload emitted to output windows and the operator UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotContentEvent {
    pub slot: u8,
    pub kind: String, // "scripture" | "lyrics" | "image" | "video" | "blank"
    pub title: String,
    pub label: String,
    pub lines: Vec<String>,
    /// Verse number of each line, when several verses are shown together.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub verses: Vec<String>,
    pub page: Option<String>, // "2 of 31"
    /// The small copyright line under a song.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    pub image_path: Option<String>,
    pub video_path: Option<String>,
    pub blank: bool,
    pub style: SlotStyle,
    /// True when Step(+1) has more content (drives auto-advance).
    pub has_next: bool,
    /// Translation tag of the primary scripture ("KJV"), set when paired.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Second column: same verse in the paired translation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair: Option<PairEvent>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotView {
    pub slot: u8,
    pub monitor: Option<String>,
    pub mode: DisplayMode,
    pub blank: bool,
    pub window_open: bool,
    pub degraded: bool,
    pub active: bool,
    /// The display this one copies, if any ("Same as display N").
    pub follow: Option<u8>,
    /// Shows the followed display as the speaker's view: the text, what
    /// comes next and a clock.
    pub speaker: bool,
    /// What Next will show. Only filled in for the speaker's view.
    pub next: Option<NextPart>,
    /// Configured second Bible version for this slot: None | "kjv" | "asv".
    pub pair_version: Option<String>,
    /// Auto-advance interval in ms (0 = off).
    pub auto_advance_ms: u64,
    /// Lines of a song shown at a time (0 = the whole part).
    pub lyric_lines: u8,
    /// The parts of the song or slide set, each once, to jump to.
    pub parts: Vec<PartView>,
    pub content: SlotContentEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartView {
    pub key: String,
    pub label: String,
    pub current: bool,
}

/// What comes after the text on screen, for the speaker's view.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextPart {
    pub label: String,
    pub lines: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub verses: Vec<String>,
}

struct SlotState {
    monitor: Option<String>,
    /// Shows whatever this slot shows, in its own look and on its own
    /// monitor. Never points at a slot that is itself following.
    follow: Option<u8>,
    /// Only while following: the speaker's view instead of a plain copy.
    speaker: bool,
    mode: DisplayMode,
    blank: bool,
    degraded: bool,
    style: SlotStyle,
    content: Option<SlotContent>,
    /// Same scripture in the paired translation, stepped in lockstep.
    pair: Option<SectionedContent>,
    /// The configured pairing for this slot ("kjv"/"asv"), persisted.
    pair_version: Option<String>,
    /// Auto-advance interval in ms (0 = off): step forward automatically.
    auto_advance_ms: u64,
    /// Lines of a song shown at a time (0 = the whole part).
    lyric_lines: u8,
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            monitor: None,
            follow: None,
            speaker: false,
            mode: DisplayMode::Manual,
            blank: false,
            degraded: false,
            style: SlotStyle::default(),
            content: None,
            pair: None,
            pair_version: None,
            auto_advance_ms: 0,
            lyric_lines: 0,
        }
    }
}

#[derive(Clone)]
pub struct DisplayManager {
    slots: Arc<Mutex<Vec<SlotState>>>,
    active: Arc<std::sync::atomic::AtomicU8>,
}

impl Default for DisplayManager {
    fn default() -> Self {
        Self {
            slots: Arc::new(Mutex::new(
                (0..SLOT_COUNT).map(|_| SlotState::default()).collect(),
            )),
            active: Arc::new(std::sync::atomic::AtomicU8::new(1)),
        }
    }
}

/// The keys of the verses joined in a section.
fn verses_of(section: &LabeledSection) -> Vec<String> {
    let chapter = section.key.rsplit_once('.').map_or("", |(c, _)| c);
    section.verses.iter().map(|v| format!("{chapter}.{v}")).collect()
}

/// Index of the slot whose content `slot` shows: its own, or the one it
/// follows. Everything except look and monitor is read and written there, so
/// a change made to either display always reaches both.
fn source_index(slots: &[SlotState], slot: u8) -> usize {
    let own = (slot as usize).clamp(1, SLOT_COUNT) - 1;
    slots[own].follow.map_or(own, |leader| (leader - 1) as usize)
}

fn view_of(slots: &[SlotState], slot: u8, active: u8, window_open: bool) -> SlotView {
    let own = &slots[(slot as usize).clamp(1, SLOT_COUNT) - 1];
    let source = &slots[source_index(slots, slot)];
    let mut content = content_event(slot, source);
    content.style = own.style.clone();
    SlotView {
        slot,
        monitor: own.monitor.clone(),
        mode: source.mode,
        blank: source.blank,
        window_open,
        degraded: own.degraded,
        active: slot == active,
        follow: own.follow,
        speaker: own.speaker,
        next: if own.speaker { next_part(source) } else { None },
        pair_version: source.pair_version.clone(),
        // Only the display being followed runs the timer, or two open
        // outputs would each step the passage.
        auto_advance_ms: if own.follow.is_some() { 0 } else { source.auto_advance_ms },
        lyric_lines: source.lyric_lines,
        parts: parts_of(source),
        content,
    }
}

/// Scripture has none: a chapter is walked verse by verse.
fn parts_of(state: &SlotState) -> Vec<PartView> {
    let Some(SlotContent::Sections(c)) = &state.content else { return Vec::new() };
    if c.kind == RenderKind::Scripture {
        return Vec::new();
    }
    let current = c.current_key().map(part_key);
    let mut parts: Vec<PartView> = Vec::new();
    for s in &c.sections {
        let key = part_key(&s.key);
        if !parts.iter().any(|p| p.key == key) {
            parts.push(PartView { key: key.into(), label: s.label.clone(), current: current == Some(key) });
        }
    }
    parts
}

/// What Next would bring: the slide's next line, the song's next lines, or
/// the next section.
fn next_part(state: &SlotState) -> Option<NextPart> {
    let Some(SlotContent::Sections(c)) = &state.content else { return None };
    let current = c.sections.get(c.index)?;
    if c.reveal < current.lines.len() {
        return Some(NextPart {
            label: current.label.clone(),
            lines: vec![current.lines[c.reveal].clone()],
            verses: Vec::new(),
        });
    }
    let at_once = state.lyric_lines as usize;
    let (groups, group) = c.groups(c.index, at_once);
    if let Some(&(from, to)) = groups.get(group + 1) {
        return Some(NextPart {
            label: current.label.clone(),
            lines: current.lines[from..to].to_vec(),
            verses: Vec::new(),
        });
    }
    let next = c.sections.get(c.index + 1)?;
    let (_, to) = c.groups(c.index + 1, at_once).0[0];
    Some(NextPart {
        label: next.label.clone(),
        lines: c.as_shown(&next.lines[..to]),
        verses: next.verses.clone(),
    })
}

fn empty_event(slot: u8) -> SlotContentEvent {
    SlotContentEvent {
        slot,
        kind: "blank".into(),
        title: String::new(),
        label: String::new(),
        lines: Vec::new(),
        verses: Vec::new(),
        page: None,
        credit: None,
        image_path: None,
        video_path: None,
        blank: true,
        style: SlotStyle::default(),
        has_next: false,
        version: None,
        pair: None,
    }
}

/// "John (KJV)" → "KJV" — the translation tag shown over a paired column.
/// Only bible titles carry a parenthetical, and only scripture is paired.
fn version_tag(title: &str) -> Option<String> {
    let t = title.trim();
    t.ends_with(')')
        .then(|| {
            t.rfind('(')
                .map(|i| t[i + 1..t.len() - 1].trim().to_string())
        })
        .flatten()
        .filter(|s| !s.is_empty())
}

fn content_event(slot: u8, state: &SlotState) -> SlotContentEvent {
    let mut ev = match &state.content {
        None => empty_event(slot),
        Some(SlotContent::Media {
            title,
            image_path,
            video_path,
        }) => SlotContentEvent {
            slot,
            kind: if video_path.is_some() { "video" } else { "image" }.into(),
            title: title.clone(),
            label: String::new(),
            lines: Vec::new(),
            verses: Vec::new(),
            page: None,
            credit: None,
            image_path: image_path.clone(),
            video_path: video_path.clone(),
            blank: false,
            style: state.style.clone(),
            has_next: false,
            version: None,
            pair: None,
        },
        Some(SlotContent::Sections(c)) => {
            let index = c.index.min(c.sections.len() - 1);
            let sec = &c.sections[index];
            let (groups, group) = c.groups(index, state.lyric_lines as usize);
            let shown = if groups.len() > 1 {
                &sec.lines[groups[group].0..groups[group].1]
            } else if c.reveal >= sec.lines.len() {
                &sec.lines[..]
            } else {
                &sec.lines[..c.reveal.max(1)]
            };
            let page = if c.kind == RenderKind::Slide && c.reveal != usize::MAX {
                // Slides reveal line by line: show both positions.
                let line = c.reveal.min(sec.lines.len());
                format!("{} of {} · line {} of {}", c.index + 1, c.sections.len(), line, sec.lines.len())
            } else if c.kind == RenderKind::Scripture {
                // Counted in verses, however many are shown together.
                let count = |s: &[LabeledSection]| s.iter().map(|s| s.verses.len().max(1)).sum::<usize>();
                let from = count(&c.sections[..c.index.min(c.sections.len() - 1)]) + 1;
                let to = from + sec.verses.len().max(1) - 1;
                let shown = if to > from { format!("{from}-{to}") } else { from.to_string() };
                format!("{shown} of {}", count(&c.sections))
            } else if groups.len() > 1 {
                let (from, to) = groups[group];
                let shown = if to - from > 1 { format!("lines {}-{to}", from + 1) } else { format!("line {to}") };
                format!("{} of {} · {shown} of {}", index + 1, c.sections.len(), sec.lines.len())
            } else {
                format!("{} of {}", c.index + 1, c.sections.len())
            };
            let mut ev = SlotContentEvent {
                slot,
                kind: format!("{:?}", c.kind).to_lowercase(),
                title: c.title.clone(),
                label: sec.label.clone(),
                lines: c.as_shown(shown),
                verses: sec.verses.clone(),
                page: Some(page),
                credit: c.credit.clone(),
                image_path: None,
                video_path: None,
                blank: false,
                style: state.style.clone(),
                has_next: next_part(state).is_some(),
                version: None,
                pair: None,
            };
            if c.kind == RenderKind::Scripture {
                if let Some(pair) = &state.pair {
                    let psec = &pair.sections[pair.index.min(pair.sections.len() - 1)];
                    ev.pair = Some(PairEvent {
                        version: version_tag(&pair.title).unwrap_or_default(),
                        label: psec.label.clone(),
                        lines: pair.as_shown(&psec.lines),
                        verses: psec.verses.clone(),
                    });
                    ev.version = version_tag(&c.title);
                }
            }
            ev
        }
    };
    if state.blank {
        ev.kind = "blank".into();
        ev.blank = true;
        ev.pair = None;
        ev.has_next = false;
    }
    ev
}

impl DisplayManager {
    pub fn new() -> Self {
        Self::default()
    }

    // ---- Active display (hotkey target) -----------------------------------

    pub fn active_display(&self) -> u8 {
        let a = self.active.load(std::sync::atomic::Ordering::Relaxed);
        if (1..=SLOT_COUNT as u8).contains(&a) { a } else { 1 }
    }

    pub fn set_active_display(&self, slot: u8) {
        if (1..=SLOT_COUNT as u8).contains(&slot) {
            self.active
                .store(slot, std::sync::atomic::Ordering::Relaxed);
        }
    }

    // ---- Style --------------------------------------------------------------

    pub fn style_of(&self, slot: u8) -> SlotStyle {
        self.slots.lock()[(slot as usize).clamp(1, SLOT_COUNT) - 1].style.clone()
    }

    pub fn set_style(&self, slot: u8, mut style: SlotStyle) {
        style.validate();
        self.slots.lock()[(slot as usize).clamp(1, SLOT_COUNT) - 1].style = style.clone();
    }

    /// Load persisted per-slot styles at startup (missing keys keep defaults).
    pub fn load_styles(&self, store: &ContentStore) {
        for slot in 1..=SLOT_COUNT as u8 {
            if let Ok(Some(raw)) = store.get_setting(&format!("display_style_{slot}")) {
                if let Ok(mut s) = serde_json::from_str::<SlotStyle>(&raw) {
                    s.validate();
                    self.slots.lock()[(slot - 1) as usize].style = s;
                }
            }
        }
    }

    pub fn save_style(&self, store: &ContentStore, slot: u8) -> Result<(), String> {
        let style = self.style_of(slot);
        store
            .set_setting(
                &format!("display_style_{slot}"),
                &serde_json::to_string(&style).unwrap(),
            )
            .map_err(|e| e.to_string())
    }

    pub fn slots(&self) -> Vec<SlotView> {
        let active = self.active_display();
        let slots = self.slots.lock();
        // window_open is filled in by the command layer (needs AppHandle).
        (1..=SLOT_COUNT as u8)
            .map(|slot| view_of(&slots, slot, active, false))
            .collect()
    }

    // ---- "Same as display N" -----------------------------------------------

    /// The slot that holds what `slot` shows.
    pub fn source_of(&self, slot: u8) -> u8 {
        (source_index(&self.slots.lock(), slot) + 1) as u8
    }

    /// Every slot showing the same thing as `slot`, itself included.
    pub fn sharing_with(&self, slot: u8) -> Vec<u8> {
        let slots = self.slots.lock();
        let source = source_index(&slots, slot);
        (1..=SLOT_COUNT as u8)
            .filter(|s| source_index(&slots, *s) == source)
            .collect()
    }

    /// Make `slot` show whatever `leader` shows; None gives it its own
    /// content again, starting from what is on it now.
    pub fn set_follow(&self, slot: u8, leader: Option<u8>) -> Result<(), String> {
        Self::follow_locked(&mut self.slots.lock(), slot, leader)
    }

    fn follow_locked(slots: &mut [SlotState], slot: u8, leader: Option<u8>) -> Result<(), String> {
        let valid = 1..=SLOT_COUNT as u8;
        if !valid.contains(&slot) || leader.is_some_and(|l| !valid.contains(&l)) {
            return Err("slot must be 1-5".into());
        }
        let own = (slot - 1) as usize;
        let Some(leader) = leader else {
            let source = source_index(slots, slot);
            if source != own {
                slots[own].content = slots[source].content.clone();
                slots[own].blank = slots[source].blank;
                slots[own].pair = None; // the command layer re-attaches it
                slots[own].follow = None;
                slots[own].speaker = false;
            }
            return Ok(());
        };
        let source = source_index(slots, leader);
        if source == own {
            return Err(format!("display {leader} already shows the same as display {slot}"));
        }
        // Displays that were following this one move along with it.
        for s in slots.iter_mut().filter(|s| s.follow == Some(slot)) {
            s.follow = Some((source + 1) as u8);
        }
        slots[own].follow = Some((source + 1) as u8);
        slots[own].speaker = false;
        Ok(())
    }

    /// Turn a display that follows another into the speaker's view of it, or
    /// back into a plain copy. A display with its own content stays as it is.
    pub fn set_speaker(&self, slot: u8, on: bool) {
        let mut slots = self.slots.lock();
        let own = &mut slots[(slot as usize).clamp(1, SLOT_COUNT) - 1];
        own.speaker = on && own.follow.is_some();
    }

    pub fn load_follows(&self, store: &ContentStore) {
        for slot in 1..=SLOT_COUNT as u8 {
            if let Ok(Some(raw)) = store.get_setting(&format!("display_follow_{slot}")) {
                if let Ok(leader) = raw.parse::<u8>() {
                    let _ = self.set_follow(slot, Some(leader));
                }
            }
            if let Ok(Some(raw)) = store.get_setting(&format!("display_speaker_{slot}")) {
                self.set_speaker(slot, raw == "1");
            }
        }
    }

    /// Save all of them: setting one can move others along.
    pub fn save_follows(&self, store: &ContentStore) -> Result<(), String> {
        let follows: Vec<_> = self.slots.lock().iter().map(|s| (s.follow, s.speaker)).collect();
        for (i, (f, speaker)) in follows.iter().enumerate() {
            store
                .set_setting(&format!("display_speaker_{}", i + 1), if *speaker { "1" } else { "" })
                .map_err(|e| e.to_string())?;
            store
                .set_setting(
                    &format!("display_follow_{}", i + 1),
                    &f.map(|n| n.to_string()).unwrap_or_default(),
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn set_monitor(&self, slot: u8, monitor: Option<String>) {
        let mut slots = self.slots.lock();
        slots[(slot as usize).clamp(1, SLOT_COUNT) - 1].monitor = monitor;
    }

    pub fn set_mode(&self, slot: u8, mode: DisplayMode) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].mode = mode;
    }

    pub fn set_blank(&self, slot: u8, blank: bool) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].blank = blank;
    }

    pub fn set_sections(&self, slot: u8, content: SectionedContent) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        st.content = Some(SlotContent::Sections(content));
        st.pair = None; // stale pairing — the projection path re-attaches
        st.blank = false;
    }

    // ---- Two-version pairing ----------------------------------------------

    /// The configured second translation for this slot: None | "kjv" | "asv".
    pub fn pair_version_of(&self, slot: u8) -> Option<String> {
        let slots = self.slots.lock();
        slots[source_index(&slots, slot)].pair_version.clone()
    }

    /// Auto-advance interval (ms) for a slot (0 = off).
    pub fn auto_advance_of(&self, slot: u8) -> u64 {
        let slots = self.slots.lock();
        slots[source_index(&slots, slot)].auto_advance_ms
    }

    pub fn set_auto_advance(&self, slot: u8, ms: u64) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].auto_advance_ms = ms;
    }

    pub fn set_lyric_lines(&self, slot: u8, lines: u8) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].lyric_lines = lines;
    }

    /// Load the saved "lines at a time" settings at startup (missing = all).
    pub fn load_lyric_lines(&self, store: &ContentStore) {
        for slot in 1..=SLOT_COUNT as u8 {
            if let Ok(Some(raw)) = store.get_setting(&format!("display_lines_{slot}")) {
                if let Ok(lines) = raw.parse::<u8>() {
                    self.set_lyric_lines(slot, lines);
                }
            }
        }
    }

    /// Load persisted auto-advance settings at startup (missing keys = off).
    pub fn load_auto_advance(&self, store: &ContentStore) {
        for slot in 1..=SLOT_COUNT as u8 {
            if let Ok(Some(raw)) = store.get_setting(&format!("display_auto_{slot}")) {
                if let Ok(ms) = raw.parse::<u64>() {
                    self.set_auto_advance(slot, ms);
                }
            }
        }
    }

    pub fn set_pair_version(&self, slot: u8, version: Option<String>) {
        let v = version.filter(|v| crate::content::seed::is_bible(v));
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].pair_version = v;
    }

    /// Load persisted pair settings at startup (missing keys keep Off).
    pub fn load_pair_versions(&self, store: &ContentStore) {
        for slot in 1..=SLOT_COUNT as u8 {
            if let Ok(Some(raw)) = store.get_setting(&format!("display_pair_{slot}")) {
                self.set_pair_version(slot, Some(raw));
            }
        }
    }

    /// Attach the companion scripture and line it up with the primary's
    /// current verse. None removes the second column.
    pub fn set_pair(&self, slot: u8, pair: Option<SectionedContent>) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        st.pair = pair;
        Self::sync_pair_locked(st);
    }

    fn sync_pair_locked(st: &mut SlotState) {
        let Some(SlotContent::Sections(primary)) = &st.content else {
            return;
        };
        let Some(key) = primary.current_key().map(str::to_string) else {
            return;
        };
        if let Some(pair) = &mut st.pair {
            pair.seek_key(&key);
        }
    }

    /// Item id + current verse key of the scripture on a slot — used to
    /// re-resolve a pairing when the operator toggles it mid-show.
    pub fn current_scripture(&self, slot: u8) -> Option<(String, String)> {
        let slots = self.slots.lock();
        match &slots[source_index(&slots, slot)].content {
            Some(SlotContent::Sections(c)) if c.kind == RenderKind::Scripture => {
                c.current_key().map(|k| (c.item_id.clone(), k.to_string()))
            }
            _ => None,
        }
    }

    /// The verses joined on each screen of the scripture on a slot.
    pub fn verse_pages(&self, slot: u8) -> Vec<Vec<String>> {
        let slots = self.slots.lock();
        let Some(SlotContent::Sections(c)) = &slots[source_index(&slots, slot)].content else {
            return Vec::new();
        };
        c.sections.iter().filter(|s| !s.verses.is_empty()).map(verses_of).collect()
    }

    /// Whether a passage of several verses is on screen with `verse` in it.
    pub fn passage_shows(&self, slot: u8, verse: &str) -> bool {
        let slots = self.slots.lock();
        let state = &slots[source_index(&slots, slot)];
        let Some(SlotContent::Sections(c)) = &state.content else { return false };
        !state.blank && c.sections.get(c.index).is_some_and(|s| verses_of(s).iter().any(|k| k == verse))
    }

    /// Whether a display is showing this library item now.
    pub fn shows_item(&self, item_id: &str) -> bool {
        let slots = self.slots.lock();
        slots.iter().any(|s| !s.blank && matches!(&s.content, Some(SlotContent::Sections(c)) if c.item_id == item_id))
    }

    /// Snapshot the paired column so an automatic show can restore it.
    pub fn pair_snapshot(&self, slot: u8) -> Option<SectionedContent> {
        let slots = self.slots.lock();
        slots[source_index(&slots, slot)].pair.clone()
    }

    /// Restore a full slot (primary + pair) — the undo path.
    pub fn restore_sections(
        &self,
        slot: u8,
        primary: SectionedContent,
        pair: Option<SectionedContent>,
    ) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        st.content = Some(SlotContent::Sections(primary));
        st.pair = pair;
        st.blank = false;
        Self::sync_pair_locked(st);
    }

    /// First slot set to AUTO (1-based), if any — the default target
    /// Automatic-mode voice suggestions project themselves onto.
    pub fn find_auto_slot(&self) -> Option<u8> {
        let slots = self.slots.lock();
        (1..=SLOT_COUNT as u8)
            .find(|s| slots[source_index(&slots, *s)].mode == DisplayMode::Auto)
    }

    /// Resolve where Automatic-mode suggestions project. `"auto"` (the
    /// default) picks the first AUTO slot; `"1"`..=`"5"` pins a specific
    /// slot regardless of its mode — except LOCK, which always protects a
    /// slot from automation. Anything unresolvable → None (cards only).
    pub fn auto_target_slot(&self, target: &str) -> Option<u8> {
        let t = target.trim();
        if t.eq_ignore_ascii_case("auto") {
            return self.find_auto_slot();
        }
        let n: u8 = t.parse().ok()?;
        if (1..=SLOT_COUNT as u8).contains(&n) {
            let slots = self.slots.lock();
            let mode = slots[source_index(&slots, n)].mode;
            (mode != DisplayMode::Lock).then_some(n)
        } else {
            None
        }
    }

    /// Snapshot a slot's current text content so an automatic show can be
    /// undone by restoring what was there before.
    pub fn content_snapshot(&self, slot: u8) -> Option<SectionedContent> {
        let slots = self.slots.lock();
        match &slots[source_index(&slots, slot)].content {
            Some(SlotContent::Sections(c)) => Some(c.clone()),
            _ => None,
        }
    }

    pub fn set_media(&self, slot: u8, title: String, image_path: Option<String>, video_path: Option<String>) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        st.content = Some(SlotContent::Media {
            title,
            image_path,
            video_path,
        });
        st.pair = None; // media replaces scripture; pairing re-attaches later
        st.blank = false;
    }

    pub fn mark_degraded(&self, slot: u8, degraded: bool) {
        let mut slots = self.slots.lock();
        slots[(slot as usize).clamp(1, SLOT_COUNT) - 1].degraded = degraded;
    }

    /// Go to a part of the song or slide set, whatever is on screen now, and
    /// bring a blanked display back. A part sung several times: the coming
    /// one, so Next goes on from there. The part already on screen starts
    /// again. False when there is no such part.
    pub fn jump(&self, slot: u8, key: &str) -> bool {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        let Some(SlotContent::Sections(c)) = &mut st.content else {
            return false;
        };
        if c.kind == RenderKind::Scripture {
            return false;
        }
        let places: Vec<usize> =
            (0..c.sections.len()).filter(|&i| part_key(&c.sections[i].key) == key).collect();
        let Some(&place) = places.iter().find(|&&i| i >= c.index).or(places.last()) else {
            return false;
        };
        c.index = place;
        c.line = 0;
        if c.reveal != usize::MAX {
            c.reveal = 1;
        }
        st.blank = false;
        true
    }

    /// Advance within the sectioned content. Songs move by the lines shown at
    /// a time. Slides reveal line by line:
    /// Next adds a line, then moves on; Prev takes a line back, then the
    /// previous slide's last reveal. The paired version (if any) follows
    /// verse-for-verse. Returns true if moved.
    pub fn step(&self, slot: u8, delta: i32) -> bool {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        let st = &mut slots[source];
        if st.blank {
            st.blank = false; // next from blank returns to content
            return true;
        }
        let Some(SlotContent::Sections(c)) = &mut st.content else {
            return false;
        };
        if c.sections.is_empty() {
            return false;
        }
        // Line-by-line reveal for slides (before crossing to another
        // slide); sets stored with revealLines: false step whole slides.
        if c.kind == RenderKind::Slide && c.reveal != usize::MAX {
            let len = c.sections[c.index.min(c.sections.len() - 1)].lines.len();
            if delta > 0 && c.reveal < len {
                c.reveal += 1;
                return true;
            }
            if delta < 0 && c.reveal > 1 {
                c.reveal -= 1;
                return true;
            }
        }
        let (groups, group) = c.groups(c.index.min(c.sections.len() - 1), st.lyric_lines as usize);
        if let Some(g) = group.checked_add_signed(delta.signum() as isize).and_then(|g| groups.get(g)) {
            c.line = g.0;
            return delta != 0;
        }
        let next = c.index as i32 + delta;
        if next < 0 || next >= c.sections.len() as i32 {
            return false;
        }
        c.index = next as usize;
        // Coming back to a part shows its last lines.
        c.line = if delta < 0 { c.sections[c.index].lines.len().saturating_sub(1) } else { 0 };
        c.reveal = if c.kind == RenderKind::Slide && c.reveal != usize::MAX {
            // Entering forward shows the first line; coming back shows the
            // whole slide (you were heading to the previous one).
            if delta < 0 { c.sections[c.index].lines.len().max(1) } else { 1 }
        } else {
            usize::MAX
        };
        let key = c.current_key().map(str::to_string);
        if let (Some(key), Some(pair)) = (key, &mut st.pair) {
            pair.seek_key(&key); // absent key: pair stays on its verse
        }
        true
    }

    pub fn clear_content(&self, slot: u8) {
        let mut slots = self.slots.lock();
        let source = source_index(&slots, slot);
        slots[source].content = None;
    }

    // ---- Profiles ----------------------------------------------------------

    pub fn save_profile(&self, store: &ContentStore, name: &str) -> Result<(), String> {
        let mut profiles = load_profiles(store)?;
        profiles.retain(|p| p.name != name);
        let slots = self.slots.lock();
        profiles.push(DisplayProfile {
            name: name.to_string(),
            slots: slots
                .iter()
                .map(|s| ProfileSlot {
                    monitor: s.monitor.clone(),
                    mode: s.mode,
                    style: s.style.clone(),
                    follow: s.follow,
                    speaker: s.speaker,
                })
                .collect(),
        });
        store
            .set_setting(PROFILES_KEY, &serde_json::to_string(&profiles).unwrap())
            .map_err(|e| e.to_string())
    }

    pub fn apply_profile(&self, store: &ContentStore, name: &str) -> Result<(), String> {
        let profiles = load_profiles(store)?;
        let p = profiles
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("profile not found: {name}"))?;
        let mut slots = self.slots.lock();
        let mut follows = Vec::new();
        for (i, ps) in p.slots.into_iter().enumerate().take(SLOT_COUNT) {
            slots[i].monitor = ps.monitor;
            slots[i].mode = ps.mode;
            slots[i].style = ps.style;
            follows.push((ps.follow, ps.speaker));
        }
        // Release every link first, so the saved ones cannot clash with them.
        for i in 0..follows.len() {
            let _ = Self::follow_locked(&mut slots, (i + 1) as u8, None);
        }
        for (i, (leader, speaker)) in follows.into_iter().enumerate() {
            if leader.is_some() && Self::follow_locked(&mut slots, (i + 1) as u8, leader).is_ok() {
                slots[i].speaker = speaker;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSlot {
    pub monitor: Option<String>,
    pub mode: DisplayMode,
    #[serde(default)]
    pub style: SlotStyle,
    #[serde(default)]
    pub follow: Option<u8>,
    #[serde(default)]
    pub speaker: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayProfile {
    pub name: String,
    pub slots: Vec<ProfileSlot>,
}

pub fn load_profiles(store: &ContentStore) -> Result<Vec<DisplayProfile>, String> {
    let raw = store
        .get_setting(PROFILES_KEY)
        .ok()
        .flatten()
        .unwrap_or_default();
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::model::{ItemType, Section};

    /// A range is shown together, Next goes to the verse after it, and the
    /// second version keeps to the same verses.
    #[test]
    fn range_steps_as_one() {
        use crate::content::model::join_verses;
        let pages = vec![vec!["john.3.2".to_string(), "john.3.3".into()]];
        let chapter = |book: &str| {
            join_verses(
                (1..=4).map(|v| sec(&format!("john.3.{v}"), &format!("{book} 3:{v}"), &format!("{book} {v}"))).collect(),
                &pages,
            )
        };
        let content = |id: &str, title: &str, book: &str| {
            SectionedContent::with_index(id.into(), RenderKind::Scripture, title.into(), chapter(book), 1)
        };
        let mgr = DisplayManager::new();
        mgr.set_sections(1, content("bible-kjv-john", "John (KJV)", "John"));
        assert_eq!(mgr.verse_pages(1), pages);
        mgr.set_pair(1, Some(content("bible-asante-john", "Yohane (Asante Twi)", "Yohane")));
        let now = || mgr.slots().swap_remove(0).content;

        let c = now();
        assert_eq!((c.label.as_str(), c.page.as_deref()), ("John 3:2-3", Some("2-3 of 4")));
        assert_eq!((c.lines.len(), c.verses.join(",")), (2, "2,3".into()));
        assert_eq!(c.pair.unwrap().label, "Yohane 3:2-3");
        assert!(mgr.passage_shows(1, "john.3.3") && !mgr.passage_shows(1, "john.3.4"));

        assert!(mgr.step(1, 1));
        let c = now();
        assert_eq!((c.label.as_str(), c.page.as_deref()), ("John 3:4", Some("4 of 4")));
        assert_eq!(c.pair.unwrap().label, "Yohane 3:4");
        assert!(!mgr.passage_shows(1, "john.3.4"), "a single verse is no passage");
        assert!(mgr.step(1, -1) && mgr.step(1, -1));
        assert_eq!(now().label, "John 3:1");
    }

    /// Automatic-mode targeting: no slot is AUTO by default (explicit
    /// operator opt-in), and the first AUTO slot wins.
    #[test]
    fn auto_slot_targeting() {
        let mgr = DisplayManager::new();
        assert_eq!(mgr.find_auto_slot(), None, "all slots default to MANUAL");

        mgr.set_mode(3, DisplayMode::Auto);
        mgr.set_mode(5, DisplayMode::Auto);
        assert_eq!(mgr.find_auto_slot(), Some(3), "first AUTO slot is the target");

        mgr.set_mode(3, DisplayMode::Manual);
        assert_eq!(mgr.find_auto_slot(), Some(5));
    }

    /// Pinned auto-show targets: "auto" keeps the first-AUTO behavior,
    /// "1".."5" pins a slot, and LOCK always protects the pinned slot.
    #[test]
    fn auto_target_routing() {
        let mgr = DisplayManager::new();
        assert_eq!(mgr.auto_target_slot("auto"), None, "no AUTO slot → no target");

        mgr.set_mode(4, DisplayMode::Auto);
        assert_eq!(mgr.auto_target_slot("auto"), Some(4));
        assert_eq!(mgr.auto_target_slot("2"), Some(2), "pin works on a MANUAL slot");

        mgr.set_mode(2, DisplayMode::Lock);
        assert_eq!(mgr.auto_target_slot("2"), None, "LOCK protects the pinned slot");
        assert_eq!(mgr.auto_target_slot("auto"), Some(4), "auto routing ignores LOCK slots");

        assert_eq!(mgr.auto_target_slot("9"), None, "out of range");
        assert_eq!(mgr.auto_target_slot("bogus"), None, "garbage → no target");
    }

    /// Theme fields survive validation: legacy stored styles (without the
    /// new fields) deserialize to defaults, and empty images clear.
    #[test]
    fn style_theme_fields_roundtrip() {
        let legacy = serde_json::json!({
            "fontFamily": "Georgia, serif",
            "fontSize": 5.0,
            "textColor": "#ffffff",
            "bgColor": "#000000"
        });
        let mut s: SlotStyle = serde_json::from_value(legacy).expect("legacy style deserializes");
        assert_eq!(s.align, "center");
        assert!(s.bg_image.is_none());
        assert!(s.text_shadow, "shadow defaults on to keep the classic look");
        assert_eq!(s.transition, "none");
        s.transition = "diagonal".into();
        s.validate();
        assert_eq!(s.transition, "none", "unknown transition falls back");
        s.transition = "fade".into();
        s.validate();
        assert_eq!(s.transition, "fade", "valid transition survives");
        s.validate();
        assert_eq!(s.align, "center");

        s.align = "left".into();
        s.bg_image = Some("   ".into());
        s.validate();
        assert_eq!(s.align, "left");
        assert!(s.bg_image.is_none(), "blank path clears");

        s.align = "diagonal".into();
        s.validate();
        assert_eq!(s.align, "center", "unknown alignment falls back");

        let round: SlotStyle =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(round.align, s.align);
        assert_eq!(round.text_shadow, s.text_shadow);
    }

    fn sec(key: &str, label: &str, text: &str) -> LabeledSection {
        LabeledSection { key: key.into(), label: label.into(), lines: vec![text.into()], verses: Vec::new() }
    }

    fn scripture(id: &str, title: &str, keys: &[&str], index: usize) -> SectionedContent {
        SectionedContent::with_index(
            id.into(),
            RenderKind::Scripture,
            title.into(),
            keys.iter()
                .enumerate()
                .map(|(i, k)| sec(k, &format!("John 3:{}", 16 + i), &format!("verse {k}")))
                .collect(),
            index,
        )
    }

    /// Two-version display: the companion follows verse-for-verse while
    /// stepping, and holds its verse when its translation lacks a key.
    #[test]
    fn pair_display_and_lockstep() {
        let mgr = DisplayManager::new();
        let keys = ["john.3.16", "john.3.17", "john.3.18"];
        mgr.set_sections(1, scripture("bible-kjv-john", "John (KJV)", &keys, 0));
        mgr.set_pair(
            1,
            Some(scripture("bible-asv-john", "John (ASV)", &keys, 0)),
        );

        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.version.as_deref(), Some("KJV"));
        let p = ev.pair.as_ref().expect("pair column on the event");
        assert_eq!(p.version, "ASV");
        assert_eq!(p.label, "John 3:16");

        mgr.step(1, 2);
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "John 3:18");
        assert_eq!(
            ev.pair.as_ref().unwrap().label,
            "John 3:18",
            "pair steps in lockstep"
        );

        // Gappy companion: verse 3:17 missing — pair holds its verse.
        let gappy = ["john.3.16", "john.3.18"];
        mgr.step(1, -2); // back to 3:16, pair re-syncs
        mgr.set_pair(1, Some(scripture("bible-asv-john", "John (ASV)", &gappy, 0)));
        mgr.step(1, 1); // primary → 3:17, pair has no 3:17
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "John 3:17");
        assert_eq!(ev.pair.as_ref().unwrap().label, "John 3:16", "missing key holds position");

        // Restore path re-syncs both columns.
        mgr.restore_sections(
            1,
            scripture("bible-kjv-john", "John (KJV)", &keys, 1),
            Some(scripture("bible-asv-john", "John (ASV)", &keys, 2)),
        );
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "John 3:17");
        assert_eq!(ev.pair.as_ref().unwrap().label, "John 3:17", "restore syncs the pair");
    }

    /// Pairing only applies to scripture; blanks and lyrics never show a
    /// second column, and unknown translations are rejected at the gate.
    #[test]
    fn pair_setting_guards() {
        let mgr = DisplayManager::new();
        mgr.set_pair_version(2, Some("niv".into()));
        assert_eq!(mgr.pair_version_of(2), None, "unknown translation rejected");
        mgr.set_pair_version(2, Some("asv".into()));
        assert_eq!(mgr.pair_version_of(2).as_deref(), Some("asv"));

        let keys = ["john.3.16"];
        mgr.set_sections(2, scripture("bible-kjv-john", "John (KJV)", &keys, 0));
        mgr.set_pair(2, Some(scripture("bible-asv-john", "John (ASV)", &keys, 0)));
        mgr.set_blank(2, true);
        let ev = content_event(2, &mgr.slots.lock()[1]);
        assert!(ev.pair.is_none(), "blank hides the second column");
        assert!(ev.blank);

        mgr.set_blank(2, false);
        let ev = content_event(2, &mgr.slots.lock()[1]);
        assert!(ev.pair.is_some(), "unblank brings the column back");

        let song = SectionedContent::new(
            "hymn-x".into(),
            RenderKind::Lyrics,
            "Amazing Grace".into(),
            vec![sec("v1", "1", "line")],
        );
        mgr.set_sections(2, song);
        let ev = content_event(2, &mgr.slots.lock()[1]);
        assert!(ev.pair.is_none(), "lyrics never pair");
    }

    #[test]
    fn version_tag_parsing() {
        assert_eq!(version_tag("John (KJV)").as_deref(), Some("KJV"));
        assert_eq!(version_tag("1 Corinthians (ASV)").as_deref(), Some("ASV"));
        assert_eq!(version_tag("Amazing Grace"), None);
        assert_eq!(version_tag("Weird ("), None);
    }

    /// Slides reveal line by line: Next adds a line, then moves to the
    /// next slide (first line only); Prev takes a line back, then steps
    /// to the previous slide's full reveal. Scripture/lyrics are unchanged
    /// (whole section at once).
    #[test]
    fn slide_reveals_line_by_line() {
        let mgr = DisplayManager::new();
        let slides = SectionedContent::new(
            "slide-x".into(),
            RenderKind::Slide,
            "Points".into(),
            vec![
                sec("p1", "Point 1", "first"),
                sec("p2", "Point 2", "second"),
                sec("p3", "Point 3", "third"),
            ],
        )
        .revealing_first_line();
        // Give slide 1 three lines; the test helper only writes one line
        // per section, so patch it directly through set_sections payload.
        let mut multi = slides.clone();
        if let Some(first) = multi.sections.get_mut(0) {
            first.lines = vec!["line one".into(), "line two".into(), "line three".into()];
        }
        mgr.set_sections(1, multi);

        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.lines, vec!["line one".to_string()], "starts on the first line");
        assert_eq!(ev.page.as_deref(), Some("1 of 3 · line 1 of 3"));

        assert!(mgr.step(1, 1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.lines, vec!["line one".to_string(), "line two".to_string()]);
        assert_eq!(ev.page.as_deref(), Some("1 of 3 · line 2 of 3"));

        // Past the last line → next slide, first line only.
        assert!(mgr.step(1, 1));
        assert!(mgr.step(1, 1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "Point 2");
        assert_eq!(ev.lines, vec!["second".to_string()]);
        assert_eq!(ev.page.as_deref(), Some("2 of 3 · line 1 of 1"));

        // Back: one-line slide → previous slide fully revealed.
        assert!(mgr.step(1, -1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "Point 1");
        assert_eq!(ev.lines.len(), 3, "previous slide restores full reveal");
        assert_eq!(ev.page.as_deref(), Some("1 of 3 · line 3 of 3"));

        // Scripture still shows whole sections and pages plainly.
        mgr.set_sections(2, scripture("bible-kjv-john", "John (KJV)", &["john.3.16", "john.3.17"], 0));
        assert!(mgr.step(2, 1));
        let ev = content_event(2, &mgr.slots.lock()[1]);
        assert_eq!(ev.page.as_deref(), Some("2 of 2"), "no line counting for scripture");
    }

    /// A slide set saved with revealLines: false shows all lines at once
    /// and Next/Prev moves whole slides (no bullet-build).
    #[test]
    fn slide_without_reveal_steps_whole_slides() {
        let mgr = DisplayManager::new();
        let mut multi = SectionedContent::new(
            "slide-x".into(),
            RenderKind::Slide,
            "Welcome".into(),
            vec![
                sec("s1", "Slide 1", "first"),
                sec("s2", "Slide 2", "second"),
            ],
        ); // no revealing_first_line() — all lines visible
        if let Some(first) = multi.sections.get_mut(0) {
            first.lines = vec!["line one".into(), "line two".into()];
        }
        mgr.set_sections(1, multi);

        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.lines.len(), 2, "all lines visible immediately");
        assert_eq!(ev.page.as_deref(), Some("1 of 2"), "no line counting");

        assert!(mgr.step(1, 1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "Slide 2", "Next jumps straight to the next slide");
        assert!(mgr.step(1, -1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.lines.len(), 2, "still whole after moving between slides");
    }

    #[test]
    fn long_verses_are_divided() {
        assert_eq!(line_groups(4, 0), [(0, 4)]);
        assert_eq!(line_groups(4, 4), [(0, 4)]);
        assert_eq!(line_groups(8, 4), [(0, 4), (4, 8)]);
        assert_eq!(line_groups(6, 4), [(0, 4), (4, 6)]);
        assert_eq!(line_groups(5, 4), [(0, 3), (3, 5)], "no line left alone");
        assert_eq!(line_groups(9, 4), [(0, 4), (4, 7), (7, 9)]);
        assert_eq!(line_groups(3, 2), [(0, 2), (2, 3)]);
        assert_eq!(line_groups(0, 2), [(0, 0)]);
    }

    /// Verse 1 (4 lines), Chorus (2), Verse 2 (4), Chorus again.
    fn song() -> SectionedContent {
        let part = |key: &str, label: &str, n: usize| {
            let mut s = sec(key, label, "");
            s.lines = (1..=n).map(|i| format!("{label} line {i}")).collect();
            s
        };
        SectionedContent::new(
            "song-x".into(),
            RenderKind::Lyrics,
            "Song".into(),
            vec![
                part("verse-1-1", "Verse 1", 4),
                part("chorus-2", "Chorus", 2),
                part("verse-2-3", "Verse 2", 4),
                part("chorus-2~2", "Chorus", 2),
            ],
        )
    }

    #[test]
    fn songs_step_a_few_lines_at_a_time() {
        let mgr = DisplayManager::new();
        mgr.set_follow(2, Some(1)).unwrap();
        mgr.set_speaker(2, true);
        mgr.set_lyric_lines(1, 2);
        mgr.set_sections(1, song());
        let first = |slot: usize| mgr.slots()[slot - 1].content.lines[0].clone();
        let v = mgr.slots().swap_remove(1);
        assert_eq!(v.content.lines, ["Verse 1 line 1", "Verse 1 line 2"]);
        assert_eq!(v.content.page.as_deref(), Some("1 of 4 · lines 1-2 of 4"));
        assert_eq!(v.next.unwrap().lines, ["Verse 1 line 3", "Verse 1 line 4"]);
        let mut seen = vec![first(1)];
        while mgr.slots()[0].content.has_next {
            assert!(mgr.step(1, 1));
            seen.push(first(1));
        }
        assert_eq!(
            seen,
            ["Verse 1 line 1", "Verse 1 line 3", "Chorus line 1", "Verse 2 line 1", "Verse 2 line 3", "Chorus line 1"]
        );
        assert!(!mgr.step(1, 1), "the song ends there");
        assert!(mgr.step(1, -1));
        assert_eq!(first(1), "Verse 2 line 3", "back to the last lines of the verse");

        // Changing the setting keeps the lines being sung on screen.
        mgr.set_lyric_lines(1, 0);
        assert_eq!(mgr.slots()[0].content.lines.len(), 4);
        mgr.set_lyric_lines(1, 2);
        assert_eq!(first(1), "Verse 2 line 3");

        // Scripture and slides are not divided.
        mgr.set_sections(1, scripture("bible-kjv-john", "John (KJV)", &["john.3.16"], 0));
        assert_eq!(mgr.slots()[0].content.page.as_deref(), Some("1 of 1"));
        assert!(mgr.slots()[0].parts.is_empty() && !mgr.jump(1, "john.3.16"));
    }

    #[test]
    fn jumping_to_a_part() {
        let mgr = DisplayManager::new();
        mgr.set_lyric_lines(1, 2);
        mgr.set_sections(1, song());
        let at = || {
            let v = mgr.slots().swap_remove(0);
            let on: Vec<_> = v.parts.iter().filter(|p| p.current).map(|p| p.label.clone()).collect();
            (v.content.page.unwrap_or_default(), on.concat())
        };
        let labels: Vec<_> = mgr.slots()[0].parts.iter().map(|p| p.label.clone()).collect();
        assert_eq!(labels, ["Verse 1", "Chorus", "Verse 2"], "each part once");
        assert!(mgr.jump(1, "verse-2-3"));
        assert_eq!(at(), ("3 of 4 · lines 1-2 of 4".into(), "Verse 2".into()));
        assert!(mgr.jump(1, "chorus-2"));
        assert_eq!(at(), ("4 of 4".into(), "Chorus".into()), "the chorus that comes next");
        assert!(mgr.jump(1, "verse-1-1"));
        mgr.step(1, 1);
        mgr.set_blank(1, true);
        assert!(mgr.jump(1, "verse-1-1"), "the same part starts again, also from blank");
        assert_eq!(at(), ("1 of 4 · lines 1-2 of 4".into(), "Verse 1".into()));
        assert!(mgr.jump(1, "chorus-2"));
        assert_eq!(at().0, "2 of 4");
        assert!(!mgr.jump(1, "bridge-9"));
    }

    #[test]
    fn lyric_lines_are_remembered() {
        let store = test_store("lyric-lines");
        store.set_setting("display_lines_2", "4").unwrap();
        let mgr = DisplayManager::new();
        mgr.load_lyric_lines(&store);
        assert_eq!((mgr.slots()[0].lyric_lines, mgr.slots()[1].lyric_lines), (0, 4));
    }

    #[test]
    fn following_shares_content_but_not_look() {
        let mgr = DisplayManager::new();
        let keys = ["john.3.16", "john.3.17", "john.3.18"];
        mgr.set_sections(1, scripture("bible-kjv-john", "John (KJV)", &keys, 0));
        mgr.set_auto_advance(1, 5_000);
        let mut style = SlotStyle::default();
        style.text_color = "#ffd98e".into();
        mgr.set_style(2, style);
        mgr.set_follow(2, Some(1)).unwrap();
        let label = |n: usize| mgr.slots()[n - 1].content.label.clone();

        assert_eq!(label(2), label(1));
        assert_eq!(mgr.slots()[1].content.style.text_color, "#ffd98e", "keeps its own look");
        assert_ne!(mgr.slots()[0].content.style.text_color, "#ffd98e");
        assert_eq!(mgr.slots()[1].auto_advance_ms, 0, "one timer, not two");
        assert_eq!(mgr.sharing_with(1), vec![1, 2]);

        // Steps, blanking and new content work from either side.
        let first = label(1);
        mgr.step(2, 1);
        assert_ne!(label(1), first);
        assert_eq!(label(2), label(1));
        mgr.set_blank(1, true);
        assert!(mgr.slots()[1].blank && mgr.slots()[1].content.blank);
        mgr.set_blank(2, false);
        assert!(!mgr.slots()[0].blank);

        // A lock on the leader protects both from automatic changes.
        mgr.set_mode(1, DisplayMode::Lock);
        assert_eq!(mgr.auto_target_slot("2"), None);

        // Letting go keeps the picture, then the two are independent.
        let shown = label(1);
        mgr.set_follow(2, None).unwrap();
        assert_eq!(label(2), shown);
        mgr.step(1, 1);
        assert_eq!(label(2), shown);
    }

    #[test]
    fn follow_never_chains_or_loops() {
        let mgr = DisplayManager::new();
        assert!(mgr.set_follow(1, Some(1)).is_err());
        assert!(mgr.set_follow(1, Some(9)).is_err());
        mgr.set_follow(2, Some(1)).unwrap();
        assert!(mgr.set_follow(1, Some(2)).is_err(), "would be a loop");
        mgr.set_follow(3, Some(2)).unwrap();
        assert_eq!(mgr.slots()[2].follow, Some(1), "goes to the source");
        mgr.set_follow(1, Some(4)).unwrap();
        assert_eq!(mgr.sharing_with(4), vec![1, 2, 3, 4], "followers move along");
    }

    #[test]
    fn follow_is_saved_and_part_of_layouts() {
        let store = test_store("follow");
        let mgr = DisplayManager::new();
        mgr.set_follow(1, Some(3)).unwrap();
        mgr.save_follows(&store).unwrap();
        mgr.save_profile(&store, "Two screens").unwrap();
        let next = DisplayManager::new();
        next.load_follows(&store);
        assert_eq!(next.slots()[0].follow, Some(3));
        // The opposite link must not get in the way of the layout.
        let other = DisplayManager::new();
        other.set_follow(3, Some(1)).unwrap();
        other.apply_profile(&store, "Two screens").unwrap();
        assert_eq!(other.slots()[0].follow, Some(3));
        assert_eq!(other.slots()[2].follow, None);
    }

    #[test]
    fn speaker_view_shows_what_comes_next() {
        let mgr = DisplayManager::new();
        let next = |n: usize| mgr.slots()[n - 1].next.clone();
        mgr.set_sections(1, scripture("bible-kjv-john", "John (KJV)", &["john.3.16", "john.3.17"], 0));
        mgr.set_speaker(2, true);
        assert!(!mgr.slots()[1].speaker, "needs a display to follow");
        mgr.set_follow(2, Some(1)).unwrap();
        mgr.set_speaker(2, true);
        assert_eq!(next(2).unwrap().label, "John 3:17");
        assert_eq!(next(1), None, "the main display is unchanged");
        // The speaker keeps the text while the room's screen is dark.
        mgr.set_blank(1, true);
        let view = &mgr.slots()[1];
        assert!(view.blank && !view.content.lines.is_empty() && view.next.is_some());
        mgr.set_blank(1, false);
        mgr.step(1, 1);
        assert_eq!(next(2), None, "end of the passage");

        // Slides: the next line first, then the next slide.
        let slide = |k: &str, lines: &[&str]| LabeledSection {
            key: k.into(),
            label: k.into(),
            lines: lines.iter().map(|l| l.to_string()).collect(),
            verses: Vec::new(),
        };
        let slides = vec![slide("A", &["one", "two"]), slide("B", &["three", "four"])];
        mgr.set_sections(
            1,
            SectionedContent::new("s".into(), RenderKind::Slide, "Points".into(), slides).revealing_first_line(),
        );
        assert_eq!(next(2).unwrap().lines, ["two"]);
        mgr.step(1, 1);
        assert_eq!(next(2).unwrap().lines, ["three", "four"]);

        // Saved, part of layouts, and gone once it has its own content.
        let store = test_store("speaker");
        mgr.save_follows(&store).unwrap();
        mgr.save_profile(&store, "Sunday").unwrap();
        let other = DisplayManager::new();
        other.load_follows(&store);
        assert!(other.slots()[1].speaker && !other.slots()[0].speaker);
        other.set_follow(2, None).unwrap();
        assert!(!other.slots()[1].speaker);
        other.apply_profile(&store, "Sunday").unwrap();
        assert!(other.slots()[1].speaker);
    }

    /// Auto-advance plumbing: has_next marks the last section (and blank/
    /// media), and the interval persists per slot.
    #[test]
    fn auto_advance_has_next_and_persistence() {
        let mgr = DisplayManager::new();
        let store = test_store("auto-advance");

        mgr.set_sections(
            1,
            scripture("bible-kjv-john", "John (KJV)", &["john.3.16", "john.3.17", "john.3.18"], 0),
        );
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert!(ev.has_next, "first of three has a next");
        mgr.step(1, 2);
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert!(!ev.has_next, "last section has no next");

        mgr.set_blank(1, true);
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert!(!ev.has_next, "blank never advances");

        assert_eq!(mgr.auto_advance_of(1), 0, "off by default");
        mgr.set_auto_advance(1, 10_000);
        assert_eq!(mgr.auto_advance_of(1), 10_000);
        mgr.load_auto_advance(&store);
        assert_eq!(mgr.auto_advance_of(1), 10_000, "load keeps in-memory value when no key");
        mgr.set_auto_advance(2, 30_000);
        mgr.set_auto_advance(2, 0);
        store.set_setting("display_auto_2", "15000").unwrap();
        mgr.load_auto_advance(&store);
        assert_eq!(mgr.auto_advance_of(2), 15_000, "load restores persisted interval");
    }

    /// Theme templates: upsert by name, delete, and style validation on
    /// the way in.
    #[test]
    fn theme_templates_roundtrip() {
        let store = test_store("templates");
        let mut style = SlotStyle::default();
        style.bg_color = "#0a1230".into();
        style.transition = "fade".into();

        assert!(load_templates(&store).is_empty(), "fresh store has none");
        save_template(&store, "Christmas", style.clone()).unwrap();
        save_template(&store, "Sunday", SlotStyle::default()).unwrap();

        let tpls = load_templates(&store);
        assert_eq!(tpls.len(), 2);
        assert_eq!(tpls[0].name, "Christmas");
        assert_eq!(tpls[0].style.bg_color, "#0a1230");
        assert_eq!(tpls[0].style.transition, "fade");

        // Upsert by name keeps one entry, with the new look.
        let mut updated = SlotStyle::default();
        updated.bg_image = Some("C:/bg.png".into());
        save_template(&store, "Christmas", updated).unwrap();
        let tpls = load_templates(&store);
        assert_eq!(tpls.len(), 2);
        let xmas = tpls.iter().find(|t| t.name == "Christmas").unwrap();
        assert_eq!(xmas.style.bg_image.as_deref(), Some("C:/bg.png"));

        // Invalid input rejected, nothing stored.
        assert!(save_template(&store, "   ", SlotStyle::default()).is_err());

        delete_template(&store, "Sunday").unwrap();
        let tpls = load_templates(&store);
        assert_eq!(tpls.len(), 1);
        assert_eq!(tpls[0].name, "Christmas");
    }

    fn test_store(tag: &str) -> ContentStore {
        let dir = std::env::temp_dir().join(format!(
            "biblelive-disp-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        ContentStore::open_at(dir).expect("open test store")
    }

    #[test]
    fn slot_content_and_stepping() {
        let mgr = DisplayManager::new();
        let sections = vec![
            LabeledSection { key: "v1".into(), label: "Verse 1".into(), lines: vec!["one".into()], verses: Vec::new() },
            LabeledSection { key: "v2".into(), label: "Verse 2".into(), lines: vec!["two".into()], verses: Vec::new() },
        ];
        mgr.set_sections(1, SectionedContent::new("i".into(), RenderKind::Lyrics, "T".into(), sections));

        // content event reflects index 0
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "Verse 1");
        assert_eq!(ev.page.as_deref(), Some("1 of 2"));

        assert!(mgr.step(1, 1));
        let ev = content_event(1, &mgr.slots.lock()[0]);
        assert_eq!(ev.label, "Verse 2");
        assert!(!mgr.step(1, 1)); // past the end
        assert!(mgr.step(1, -1));
        assert!(!mgr.step(1, -1)); // before the start

        // blanking overrides content; next from blank restores it unchanged
        mgr.set_blank(1, true);
        assert_eq!(content_event(1, &mgr.slots.lock()[0]).kind, "blank");
        mgr.step(1, 1);
        assert_eq!(content_event(1, &mgr.slots.lock()[0]).label, "Verse 1");
    }

    #[test]
    fn profiles_roundtrip() {
        let store = test_store("profiles");
        let mgr = DisplayManager::new();
        mgr.set_monitor(1, Some("SECOND MONITOR".into()));
        mgr.set_mode(2, DisplayMode::Auto);
        mgr.save_profile(&store, "Sunday Service").unwrap();

        // change things, then restore
        mgr.set_monitor(1, None);
        mgr.set_mode(2, DisplayMode::Lock);
        mgr.apply_profile(&store, "Sunday Service").unwrap();

        let views = mgr.slots();
        assert_eq!(views[0].monitor.as_deref(), Some("SECOND MONITOR"));
        assert_eq!(views[1].mode, DisplayMode::Auto);

        let list = load_profiles(&store).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Sunday Service");
    }

    #[test]
    fn song_sections_from_body_keep_lines() {
        let store = test_store("sections");
        let item = crate::content::import::import_text(
            "song-x".into(),
            "Test Song".into(),
            ItemType::Song,
            "[Verse 1]\nline one\nline two\n\n[Chorus]\npraise the Lord",
            "en",
            "public-domain",
        )
        .unwrap();
        store.insert_item(&item).unwrap();

        // chorus key = slugified label + 1-based index of its position (2)
        let (idx, sections) = store.get_song_sections("song-x", "chorus-2").unwrap().unwrap();
        assert_eq!(idx, 1);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[1].lines, vec!["praise the Lord"]);
        assert_eq!(sections[0].lines, vec!["line one", "line two"]); // line breaks preserved
    }
}

// ---- Theme templates -------------------------------------------------------

const TEMPLATES_KEY: &str = "display_templates";

/// A named, reusable output look: background image + colors + fonts +
/// alignment + shadow + transition. Saved from one display's style panel,
/// applied to any display in one click.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeTemplate {
    pub name: String,
    pub style: SlotStyle,
}

pub fn load_templates(store: &ContentStore) -> Vec<ThemeTemplate> {
    store
        .get_setting(TEMPLATES_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Save (upsert by name) the given style as a named template.
pub fn save_template(store: &ContentStore, name: &str, mut style: SlotStyle) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("template name is empty".into());
    }
    style.validate();
    let mut templates = load_templates(store);
    templates.retain(|t| t.name != name);
    templates.push(ThemeTemplate { name: name.to_string(), style });
    store
        .set_setting(TEMPLATES_KEY, &serde_json::to_string(&templates).unwrap())
        .map_err(|e| e.to_string())
}

pub fn delete_template(store: &ContentStore, name: &str) -> Result<(), String> {
    let mut templates = load_templates(store);
    templates.retain(|t| t.name != name);
    store
        .set_setting(TEMPLATES_KEY, &serde_json::to_string(&templates).unwrap())
        .map_err(|e| e.to_string())
}

// ---- Events -----------------------------------------------------------------

/// True when a slot's output is on screen. Closed outputs keep a hidden
/// window so they can reopen instantly.
pub fn output_is_open(app: &AppHandle, slot: u8) -> bool {
    app.get_webview_window(&format!("display-{slot}"))
        .is_some_and(|w| w.is_visible().unwrap_or(false))
}

/// Emit what a slot shows to output windows and the operator UI, along with
/// every other slot showing the same thing.
pub fn emit_slot(app: &AppHandle, slot: u8, mgr: &DisplayManager) {
    for slot in mgr.sharing_with(slot) {
        let open = output_is_open(app, slot);
        let view = view_of(&mgr.slots.lock(), slot, mgr.active_display(), open);
        let _ = app.emit("display-update", &view);
    }
}

pub fn emit_all_slots(app: &AppHandle, mgr: &DisplayManager) {
    for slot in 1..=SLOT_COUNT as u8 {
        emit_slot(app, slot, mgr);
    }
}
