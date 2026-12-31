//! Plays recorded clips through the real listening path (speech detection →
//! whisper → scripture matching) without a microphone. Ignored by default:
//!
//!   BL_VOICE_CASES=<cases.txt> BL_VOICE_MODEL=<ggml-*.bin> \
//!     cargo test --lib voice_check -- --ignored --nocapture
//!
//! Each line of the cases file is
//! `name|voice|rate|noise|gain|expected keys, comma separated, or -|text`,
//! with `name.wav` (16 kHz mono 16-bit) beside it.

use crate::audio::{agc_boost_segment, partial_tail, FeedOutcome, Segmenter};
use crate::content::ContentStore;
use crate::intelligence::{analyze_transcript, chapter_suggestion, settled_text, LiveMatcher};
use crate::session::ServiceState;
use crate::stt::SttEngine;
use std::path::Path;
use std::time::Instant;

const FRAME: usize = 480;

pub fn read_wav(path: &Path) -> Vec<f32> {
    let b = std::fs::read(path).expect("clip exists");
    let at = b.windows(4).position(|w| w == b"data").expect("data chunk") + 8;
    b[at..]
        .chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0)
        .collect()
}

#[test]
#[ignore]
fn voice_check() {
    let cases = std::env::var("BL_VOICE_CASES").expect("BL_VOICE_CASES");
    let model = std::env::var("BL_VOICE_MODEL").expect("BL_VOICE_MODEL");
    let dir = Path::new(&cases).parent().unwrap();
    let store = ContentStore::open_at(dir.join("store")).expect("store opens");
    let engine = SttEngine::load(Path::new(&model)).expect("model loads");
    let mut seed = 1u32;

    for line in std::fs::read_to_string(&cases).unwrap().lines() {
        let p: Vec<&str> = line.splitn(7, '|').collect();
        if p.len() < 7 {
            continue;
        }
        let (noise, gain): (f32, f32) = (p[3].parse().unwrap(), p[4].parse().unwrap());
        let clip = read_wav(&dir.join(format!("{}.wav", p[0])));
        // A quiet room before and after, as a microphone would hear it.
        let mut audio = vec![0.0f32; 24_000];
        audio.extend(clip.iter().map(|s| s * gain));
        audio.extend(vec![0.0f32; 24_000]);
        let end_of_speech = (24_000 + clip.len()) as f64 / 16_000.0;
        for s in audio.iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *s += (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * noise.max(0.001);
        }

        let service = ServiceState::new();
        let mut live = LiveMatcher::new();
        let mut last_flush = String::new();
        let mut seg = Segmenter::new(0.015).with_partial_every(2000 / 30);
        // `free` is when the engine finishes its current work, on the clip's
        // own clock; partials that arrive sooner are dropped, as in the app.
        let mut free = 0.0f64;
        let (mut stt_secs, mut match_secs) = (Vec::new(), Vec::new());
        let mut heard: Vec<String> = Vec::new();
        let mut found: Vec<(f64, String, f32, &str, String)> = Vec::new();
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
            stt_secs.push(t.elapsed().as_secs_f64());
            let mut flush = false;
            if !is_final && !text.is_empty() {
                flush = text.trim_end().ends_with(['.', '!', '?'])
                    && text.split_whitespace().count() >= 6
                    && last_flush != text;
                if flush {
                    last_flush = text.clone();
                }
                if let Some(s) = live.observe(&store, &text) {
                    if let Some(s) = service.upsert_suggestion(s) {
                        let at = now.max(free) + t.elapsed().as_secs_f64();
                        found.push((at, s.section_key, s.confidence, "live", text.clone()));
                    }
                }
            }
            if (is_final || flush) && !text.is_empty() {
                let mut finals = analyze_transcript(
                    &store,
                    &service,
                    if is_final { &text } else { settled_text(&text) },
                );
                if is_final && finals.is_empty() {
                    finals.extend(chapter_suggestion(&store, &service, &text));
                }
                for s in finals {
                    let at = now.max(free) + t.elapsed().as_secs_f64();
                    found.push((at, s.section_key, s.confidence, "checked", text.clone()));
                }
            }
            match_secs.push(t.elapsed().as_secs_f64() - stt_secs.last().unwrap());
            free = now.max(free) + t.elapsed().as_secs_f64();
            if is_final {
                live.retire();
                service.clear_utterance_suppressions();
                last_flush.clear();
                heard.push(format!("[{:02}:{:02}] {text}", now as u32 / 60, now as u32 % 60));
            }
        }

        let want: Vec<&str> = p[5].split(',').filter(|k| *k != "-").collect();
        let ok = |k: &str| {
            want.iter()
                .any(|w| k == *w || k.starts_with(&format!("{w}.")))
        };
        let wrong: Vec<_> = found.iter().filter(|f| !ok(&f.1)).collect();
        let first = found.iter().find(|f| ok(&f.1));
        let verdict = match (want.is_empty(), first, wrong.is_empty()) {
            (true, _, true) | (false, Some(_), true) => "PASS",
            (_, _, false) => "WRONG",
            _ => "MISS",
        };
        let hits = want.iter().filter(|w| found.iter().any(|f| f.1 == **w)).count();
        println!(
            "{verdict} {} | {}/{} | first {} | engine behind {:+.1}s",
            p[0],
            hits,
            want.len(),
            first.map_or("-".into(), |f| format!("{:+.1}s after speech ended", f.0 - end_of_speech)),
            free - end_of_speech,
        );
        let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        println!(
            "    {} runs, recognition {:.1}s each, matching {:.2}s each (this build)",
            stt_secs.len(),
            avg(&stt_secs),
            avg(&match_secs)
        );
        println!("    heard: {}", heard.join("\n           "));
        let mut last = String::new();
        for (at, key, conf, how, text) in &found {
            let row = format!("{key} {conf:.2} {how}");
            if row != last {
                println!("    {at:5.1}s {row}{}", if ok(key) { String::new() } else { format!("  <-- wrong, from: {text}") });
            }
            last = row;
        }
    }
}
