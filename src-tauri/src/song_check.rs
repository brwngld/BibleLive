//! Plays recorded singing through the real listening path (sound detection →
//! whisper → song suggestions) without a microphone. Ignored by default:
//!
//!   BL_SONG_CASES=<cases.txt> BL_VOICE_MODEL=<ggml-*.bin> \
//!     cargo test --lib song_check -- --ignored --nocapture
//!
//! Each line of the cases file is `file.wav|start|seconds|noise|title or -`,
//! with the file (16 kHz mono 16-bit) beside it. `title` is how the title of
//! the song begins; `-` means no song may be suggested.

use crate::audio::{agc_boost_segment, partial_tail, FeedOutcome, Segmenter};
use crate::content::ContentStore;
use crate::intelligence::SongListener;
use crate::session::ServiceState;
use crate::stt::SttEngine;
use crate::voice_check::read_wav;
use std::path::Path;
use std::time::Instant;

const FRAME: usize = 480;

#[test]
#[ignore]
fn song_check() {
    let cases = std::env::var("BL_SONG_CASES").expect("BL_SONG_CASES");
    let model = std::env::var("BL_VOICE_MODEL").expect("BL_VOICE_MODEL");
    let dir = Path::new(&cases).parent().unwrap();
    let store = ContentStore::open_at(dir.join(format!("store-{}", std::process::id()))).expect("store opens");
    let engine = SttEngine::load(Path::new(&model)).expect("model loads");
    let mut seed = 1u32;

    for line in std::fs::read_to_string(&cases).unwrap().lines() {
        let p: Vec<&str> = line.split('|').collect();
        let (start, secs): (f32, f32) = (p[1].parse().unwrap(), p[2].parse().unwrap());
        let noise: f32 = p[3].parse().unwrap();
        let clip = read_wav(&dir.join(p[0]));
        let from = (start * 16_000.0) as usize;
        let to = (from + (secs * 16_000.0) as usize).min(clip.len());
        let mut audio = clip[from..to].to_vec();
        for s in audio.iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *s += (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * noise.max(0.001);
        }

        let service = ServiceState::new();
        let mut songs = SongListener::default();
        let mut seg = Segmenter::new(0.015).with_partial_every(2000 / 30);
        // `free` is when the engine finishes its current work, on the clip's
        // own clock; partials that arrive sooner are dropped, as in the app.
        let (mut free, mut slowest) = (0.0f64, 0.0f64);
        let mut heard = 0;
        let mut found: Vec<(f64, String, String)> = Vec::new();
        for (i, frame) in audio.chunks_exact(FRAME).enumerate() {
            let now = (i + 1) as f64 * 0.03;
            let (mut buf, is_final) = match seg.feed(frame) {
                FeedOutcome::Nothing => continue,
                FeedOutcome::Partial(b) => (partial_tail(b), false),
                FeedOutcome::Final(b) => (b, true),
            };
            if !is_final && free > now {
                continue;
            }
            agc_boost_segment(&mut buf);
            let t = Instant::now();
            let text = engine.transcribe(&buf).expect("transcribes");
            free = now.max(free) + t.elapsed().as_secs_f64();
            heard += text.split_whitespace().count();
            if text.is_empty() {
                continue;
            }
            if is_final {
                println!("      [{now:5.1}] {text}");
            }
            let t = Instant::now();
            for s in songs.observe(&store, &service, &text, is_final, |_| false) {
                let what = if s.status == "pending" { s.preview.chars().take(50).collect() } else { "card taken away".into() };
                found.push((free, s.label, what));
            }
            slowest = slowest.max(t.elapsed().as_secs_f64());
        }

        let wrong: Vec<_> = found.iter().filter(|f| p[4] == "-" || !f.1.starts_with(p[4])).collect();
        let first = found.iter().find(|f| f.1.starts_with(p[4]));
        let verdict = match (p[4] == "-", first, wrong.is_empty()) {
            (true, _, true) | (false, Some(_), true) => "PASS",
            (_, _, false) => "WRONG",
            _ => "MISS",
        };
        println!(
            "{verdict} {line} | {} | {heard} words | matching at most {slowest:.2}s | engine behind {:+.1}s",
            first.map_or("nothing".into(), |f| format!("after {:.0}s", f.0)),
            free - audio.len() as f64 / 16_000.0,
        );
        for (at, title, what) in &found {
            println!("    {at:5.1}s {title}: {what}");
        }
    }
}
