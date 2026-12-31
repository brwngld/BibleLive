//! Audio Engine — signal-in, hardware-agnostic.
//!
//! The software cares about the signal it receives, not the equipment that
//! produced it. Audio enters as a configured source (default input, a chosen
//! device such as a mixer aux/bus, or a USB interface) flagged as either
//! speech-only or mixed church audio.
//!
//! Pipeline: capture (cpal) → mono mixdown → 16 kHz resample → energy VAD
//! gate with hangover → speech segments → STT worker (whisper.cpp).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

// ---- Device enumeration -----------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
}

pub fn list_input_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::platform::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let mut out = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for d in devices {
            let name = d.name().unwrap_or_else(|_| "Unknown device".into());
            let is_default = default_name.as_deref() == Some(name.as_str());
            let (rate, channels) = match d.default_input_config() {
                Ok(c) => (Some(c.sample_rate().0), Some(c.channels())),
                Err(_) => (None, None),
            };
            out.push(AudioDeviceInfo {
                name,
                is_default,
                sample_rate: rate,
                channels,
            });
        }
    }
    out
}

// ---- Voice configuration -----------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceConfig {
    /// None = system default input. Otherwise the device name
    /// (e.g. the mixer aux channel or USB interface).
    pub device: Option<String>,
    /// "speech" (speech-only aux/bus) or "mixed" (full church mix).
    pub content_type: String,
    /// Energy-gate RMS threshold on RAW (pre-gain) audio. Set it just above
    /// your room's noise floor (the diagnostics report shows both numbers):
    /// ~0.015 works for a typical quiet room with a normal speaking voice.
    pub vad_threshold: f32,
    /// Rolling window for live (partial) transcription while speech
    /// continues, in milliseconds. 2000 is a good start for Tiny on modest
    /// CPUs; shorter = snappier live text but more compute.
    pub partial_window_ms: u32,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            device: None,
            content_type: "speech".into(),
            vad_threshold: 0.015,
            partial_window_ms: 2000,
        }
    }
}

impl VoiceConfig {
    pub fn validate(&mut self) {
        if self.content_type != "speech" && self.content_type != "mixed" {
            self.content_type = "speech".into();
        }
        self.vad_threshold = self.vad_threshold.clamp(0.0005, 0.1);
        self.partial_window_ms = self.partial_window_ms.clamp(1200, 4000);
    }
}

// ---- Conversion helpers -------------------------------------------------------

/// Mix any interleaved multi-channel f32 buffer down to mono.
pub fn mix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Normalized sinc, sin(πx)/(πx).
fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// Resample mono audio to 16 kHz with a Blackman-windowed sinc kernel and an
/// anti-alias cutoff at the target Nyquist (8 kHz). Linear interpolation let
/// everything above 8 kHz alias down into the speech band and smear
/// consonants; this keeps it out. ~88 taps per output sample is transparent
/// for speech and costs <2% CPU on the capture thread.
pub fn resample_to_16k(input: &[f32], in_rate: u32) -> Vec<f32> {
    const TARGET: u32 = 16_000;
    if in_rate == TARGET || input.is_empty() {
        return input.to_vec();
    }
    let ratio = in_rate as f64 / TARGET as f64; // input steps per output sample
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    // Anti-alias cutoff in cycles per input sample (0.5 = input Nyquist).
    let cutoff = 1.0 / ratio;
    let half_width = 16.0 / cutoff; // 16 zero-crossings each side
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let t = i as f64 * ratio;
        let k0 = ((t - half_width).ceil() as isize).max(0) as usize;
        let k1 = ((t + half_width).floor() as isize).min(input.len() as isize - 1) as usize;
        let mut acc = 0.0f64;
        let mut wsum = 0.0f64;
        for k in k0..=k1 {
            let x = k as f64 - t;
            let wn = x / half_width; // window position in [-1, 1]
            let w = 0.42 + 0.5 * (std::f64::consts::PI * wn).cos()
                + 0.08 * (2.0 * std::f64::consts::PI * wn).cos();
            let s = sinc(cutoff * x) * cutoff * w;
            acc += input[k] as f64 * s;
            wsum += s;
        }
        // Normalize by the kernel mass so amplitude is preserved even at
        // buffer edges where the kernel is truncated.
        out.push(if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 });
    }
    out
}

/// Amplify a completed speech segment toward a healthy whisper input level.
/// Applied AFTER voice detection (which gates on raw levels) so quiet mics
/// still transcribe well without the noise floor ever being amplified past
/// the gate.
pub fn agc_boost_segment(seg: &mut [f32]) {
    let peak = seg.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 0.0008 {
        let gain = (0.70 / peak).min(60.0);
        if gain > 1.01 {
            for x in seg.iter_mut() {
                *x *= gain;
            }
        }
    }
}

// ---- Speech segmentation (energy VAD) ------------------------------------------

const FRAME: usize = 480; // 30 ms @ 16 kHz
const PREROLL_FRAMES: usize = 16; // ~0.5 s
const END_SILENCE_FRAMES: usize = 24; // 0.72 s hangover before a segment closes
const MIN_SPEECH_FRAMES: usize = 8; // ~0.25 s — shorter calls must not be dropped
const MAX_SEGMENT_FRAMES: usize = 400; // 12 s cap — continuous reading still yields finals

/// How fast the learned noise floor tracks the room (per quiet frame,
/// ~1.5 s time constant). Updated only on quiet frames outside speech.
const NOISE_EMA_ALPHA: f32 = 0.02;
/// Speech must rise this far above the learned noise floor to count.
const FLOOR_MULTIPLIER: f32 = 2.5;
/// The first ~1 s after start only learns the noise floor. A cold floor of
/// zero plus a sensitive threshold would classify the room itself as speech
/// from frame one, never see a quiet moment, and never recover.
const CALIBRATION_FRAMES: usize = 34;

/// Room noise stays about equally loud (6 % up and down); music does not
/// (10 % and more for an organ with a choir, 40 % for one voice).
const MUSIC_VARIES: f32 = 0.10;
/// About 3 s. Two such stretches in a row must vary, so that a noise that
/// merely starts or stops is not taken for music.
const MUSIC_FRAMES: usize = 100;

/// Standard deviation divided by the mean.
fn variation(levels: &[f32]) -> f32 {
    let mean = levels.iter().sum::<f32>() / levels.len().max(1) as f32;
    let var = levels.iter().map(|l| (l - mean).powi(2)).sum::<f32>() / levels.len().max(1) as f32;
    if mean > 0.0 { var.sqrt() / mean } else { 0.0 }
}

/// What the segmenter hands the consumer per 30 ms frame.
#[derive(Debug)]
pub enum AudioEvent {
    /// Rolling copy of the utterance so far, emitted roughly every
    /// `partial_window_ms` while speech continues. Feeds live transcription
    /// and progressive Scripture matching — never projected or finalized.
    Partial(Vec<f32>),
    /// Completed utterance after the end-of-speech pause. This is the only
    /// audio that counts as final and drives verified suggestions.
    Final(Vec<f32>),
}

/// Energy-gate VAD with pre-roll and hangover. Feed 16 kHz mono frames;
/// completed speech segments come back from `feed`.
///
/// The gate adapts to the room: a slow average of quiet-frame levels forms
/// the noise floor, and the effective threshold is the higher of the
/// configured sensitivity and floor × 2.5. A fixed threshold either misses
/// soft speech when set high or triggers on room noise when set low — the
/// room never sits still, so the detector must track it.
/// What one fed frame produced.
#[derive(Debug, PartialEq)]
pub enum FeedOutcome {
    Nothing,
    /// Rolling snapshot of the utterance so far.
    Partial(Vec<f32>),
    /// Completed utterance.
    Final(Vec<f32>),
}

pub struct Segmenter {
    threshold: f32,
    noise_floor: f32,
    cal_frames: usize,
    partial_every: usize,
    new_frames: usize,
    preroll: std::collections::VecDeque<Vec<f32>>,
    current: Vec<f32>,
    silence_frames: usize,
    speech_frames: usize,
    in_speech: bool,
    /// Levels since the last speech, to notice music taken for room noise.
    quiet_levels: Vec<f32>,
}

impl Segmenter {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
            noise_floor: 0.0,
            cal_frames: CALIBRATION_FRAMES,
            partial_every: 0,
            new_frames: 0,
            preroll: std::collections::VecDeque::with_capacity(PREROLL_FRAMES),
            current: Vec::new(),
            silence_frames: 0,
            speech_frames: 0,
            in_speech: false,
            quiet_levels: Vec::new(),
        }
    }

    /// Listening may start while the church is already singing. The music is
    /// then learned as the noise of the room, and nothing is ever loud enough.
    fn is_music(&mut self, level: f32) -> bool {
        self.quiet_levels.push(level);
        if self.quiet_levels.len() < 2 * MUSIC_FRAMES {
            return false;
        }
        let (a, b) = self.quiet_levels.split_at(MUSIC_FRAMES);
        let music = [a, b]
            .iter()
            .all(|l| variation(l) >= MUSIC_VARIES && l.iter().sum::<f32>() / l.len() as f32 >= self.threshold);
        self.quiet_levels.drain(..MUSIC_FRAMES);
        music
    }

    /// Emit a `Partial` snapshot every `frames` frames of ongoing speech
    /// (0 disables partials — tests and the audio test use this).
    pub fn with_partial_every(mut self, frames: usize) -> Self {
        self.partial_every = frames;
        self
    }

    fn effective_threshold(&self) -> f32 {
        self.threshold.max(self.noise_floor * FLOOR_MULTIPLIER)
    }

    /// Feed one 30 ms frame (480 samples, 16 kHz mono).
    pub fn feed(&mut self, frame: &[f32]) -> FeedOutcome {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();

        // Calibration: learn the room fast before gating anything.
        if self.cal_frames > 0 {
            self.cal_frames -= 1;
            self.noise_floor = if self.noise_floor == 0.0 {
                rms
            } else {
                self.noise_floor * 0.9 + rms * 0.1
            };
            if self.preroll.len() == PREROLL_FRAMES {
                self.preroll.pop_front();
            }
            self.preroll.push_back(frame.to_vec());
            return FeedOutcome::Nothing;
        }

        let mut is_speech = rms >= self.effective_threshold();
        if is_speech || self.in_speech {
            self.quiet_levels.clear();
        } else if self.is_music(rms) {
            self.noise_floor = 0.0;
            self.quiet_levels.clear();
            is_speech = rms >= self.effective_threshold();
        }

        if !self.in_speech && !is_speech {
            // Quiet moment outside speech: keep tracking the room.
            self.noise_floor = self.noise_floor * (1.0 - NOISE_EMA_ALPHA)
                + rms * NOISE_EMA_ALPHA;
        }

        if is_speech {
            self.speech_frames += 1;
            self.silence_frames = 0;
            if !self.in_speech {
                self.in_speech = true;
                self.new_frames = 0;
                // flush pre-roll into the current segment
                for f in self.preroll.drain(..) {
                    self.current.extend_from_slice(&f);
                }
            }
            self.current.extend_from_slice(frame);
            self.new_frames += 1;
        } else if self.in_speech {
            self.current.extend_from_slice(frame);
            self.new_frames += 1;
            self.silence_frames += 1;
            if self.silence_frames >= END_SILENCE_FRAMES {
                return self.finish();
            }
        } else {
            self.speech_frames = 0;
            if self.preroll.len() == PREROLL_FRAMES {
                self.preroll.pop_front();
            }
            self.preroll.push_back(frame.to_vec());
        }

        if self.current.len() >= MAX_SEGMENT_FRAMES * FRAME {
            return self.finish();
        }

        // Rolling live snapshot while the utterance is still going.
        if self.in_speech && self.partial_every > 0 && self.new_frames >= self.partial_every {
            self.new_frames = 0;
            return FeedOutcome::Partial(self.current.clone());
        }
        FeedOutcome::Nothing
    }

    fn finish(&mut self) -> FeedOutcome {
        self.in_speech = false;
        self.silence_frames = 0;
        self.new_frames = 0;
        let seg = std::mem::take(&mut self.current);
        if self.speech_frames >= MIN_SPEECH_FRAMES && seg.len() >= FRAME {
            self.speech_frames = 0;
            FeedOutcome::Final(seg)
        } else {
            self.speech_frames = 0;
            FeedOutcome::Nothing
        }
    }
}

/// Longest slice of an ongoing utterance a live partial carries. Re-sending
/// the whole utterance every window made each partial more expensive than
/// the last (a 15 s monologue ≈ 8 s of CPU per partial on a modest machine),
/// so partials queued up faster than they could run. The tail keeps live
/// text fresh at constant cost; the Final still carries everything.
pub const PARTIAL_TAIL_SAMPLES: usize = 160_000; // 10 s @ 16 kHz

/// Keep only the tail of a partial buffer (whole thing if under the cap).
pub fn partial_tail(buf: Vec<f32>) -> Vec<f32> {
    if buf.len() <= PARTIAL_TAIL_SAMPLES {
        return buf;
    }
    buf[buf.len() - PARTIAL_TAIL_SAMPLES..].to_vec()
}

// ---- Capture manager ------------------------------------------------------------

/// cpal's Stream is !Send on some platforms, so it must be owned by a single
/// dedicated thread. CaptureManager only holds the stop signal for that
/// thread, which makes it safely shareable as Tauri state.
#[derive(Clone, Default)]
pub struct CaptureManager {
    session: Arc<Mutex<Option<SessionHandle>>>,
}

struct SessionHandle {
    stop: mpsc::Sender<()>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTestResult {
    pub device: String,
    pub peak_level: f32,
    pub speech_detected: bool,
    pub transcript: String,
    pub seconds: u32,
}

impl CaptureManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_listening(&self) -> bool {
        self.session.lock().is_some()
    }

    /// Start live listening. `on_event` receives rolling `Partial`
    /// snapshots (~every `partial_window_ms`) and completed `Final`
    /// utterances (16 kHz mono f32); `on_level` receives the input level
    /// (~every 150 ms) for live meters. Both run on capture worker threads.
    pub fn start(
        &self,
        config: &VoiceConfig,
        on_event: impl FnMut(AudioEvent) + Send + 'static,
        on_level: impl Fn(f32) + Send + 'static,
    ) -> Result<(), String> {
        self.start_collector(config, on_event, on_level)
            .map(|_| ())
    }

    /// Like start(), but also hands back the live feed handle so callers
    /// (diagnostics) can inspect raw levels and applied gain.
    pub fn start_collector(
        &self,
        config: &VoiceConfig,
        on_event: impl FnMut(AudioEvent) + Send + 'static,
        on_level: impl Fn(f32) + Send + 'static,
    ) -> Result<Arc<SharedFeed>, String> {
        let mut guard = self.session.lock();
        if guard.is_some() {
            return Err("already listening".into());
        }

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let (feed_tx, feed_rx) = mpsc::channel::<Arc<SharedFeed>>();
        let config = config.clone();

        // The capture thread owns the cpal Stream for its whole lifetime.
        std::thread::spawn(move || match open_capture(&config, on_event) {
            Ok((stream, feed)) => {
                let _ = init_tx.send(Ok(()));
                let _ = feed_tx.send(Arc::clone(&feed));
                // Level forwarder: publishes the meter value until capture
                // ends, then parks the meter at zero and exits. Without the
                // running flag it looped forever re-emitting the last frozen
                // level after Stop (and every Start stacked another thread).
                let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
                {
                    let feed = Arc::clone(&feed);
                    let running = Arc::clone(&running);
                    std::thread::spawn(move || {
                        while running.load(Ordering::Relaxed) {
                            std::thread::sleep(std::time::Duration::from_millis(150));
                            on_level(latest_level(&feed));
                        }
                        on_level(0.0);
                    });
                }
                // Block until stop is requested, then drop the stream.
                loop {
                    match stop_rx.recv_timeout(std::time::Duration::from_millis(250)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
                running.store(false, Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(160));
                // stream dropped here → capture stops
            }
            Err(e) => {
                let _ = init_tx.send(Err(e));
            }
        });

        match init_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => {
                *guard = Some(SessionHandle { stop: stop_tx });
                let feed = feed_rx
                    .recv_timeout(std::time::Duration::from_secs(1))
                    .map_err(|_| "capture feed not reported".to_string())?;
                Ok(feed)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err("audio capture init timed out".into()),
        }
    }

    pub fn stop(&self) {
        if let Some(s) = self.session.lock().take() {
            let _ = s.stop.send(());
        }
    }
}

pub struct SharedFeed {
    segmenter: Mutex<Segmenter>,
    leftover: Mutex<Vec<f32>>,
    level: AtomicU32,     // f32 bits of latest frame RMS (post-gain)
    agc_peak: AtomicU32,  // f32 bits of decaying raw peak used for auto-gain
    last_gain: AtomicU32, // f32 bits of last applied gain factor
}

impl SharedFeed {
    pub fn raw_peak(&self) -> f32 {
        f32::from_bits(self.agc_peak.load(Ordering::Relaxed))
    }
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.last_gain.load(Ordering::Relaxed))
    }
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

/// Describe the device that WOULD be captured (name + actual config).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureDescription {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: String,
    pub error: Option<String>,
}

/// Resolve a configured device name to a capture device. A saved name that
/// no longer exists (settings carried to another PC, unplugged USB mixer)
/// falls back to the system default so a service keeps running, mirroring
/// the display engine's degraded-mode philosophy.
fn resolve_input_device(name: Option<&str>) -> Result<(cpal::Device, String), String> {
    let host = cpal::platform::default_host();
    if let Some(name) = name {
        let found = host
            .input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().ok().as_deref() == Some(name));
        if let Some(d) = found {
            return Ok((d, name.to_string()));
        }
    }
    host.default_input_device()
        .map(|d| (d, "System default input".to_string()))
        .ok_or_else(|| match name {
            Some(n) => format!("input device not found: {n}, and no system default input"),
            None => "no default input device".to_string(),
        })
}

pub fn describe_capture(config: &VoiceConfig) -> CaptureDescription {
    let resolved = resolve_input_device(config.device.as_deref());
    let Some((device, mut label)) = resolved.ok() else {
        return CaptureDescription {
            device: config.device.clone().unwrap_or_else(|| "default".into()),
            sample_rate: 0,
            channels: 0,
            sample_format: String::new(),
            error: Some("input device not found".into()),
        };
    };
    if let Some(saved) = &config.device {
        if saved != &label {
            label = format!("{label} (saved device \"{saved}\" not found)");
        }
    }
    match device.default_input_config() {
        Ok(c) => CaptureDescription {
            device: label,
            sample_rate: c.sample_rate().0,
            channels: c.channels(),
            sample_format: format!("{:?}", c.sample_format()),
            error: None,
        },
        Err(e) => CaptureDescription {
            device: label,
            sample_rate: 0,
            channels: 0,
            sample_format: String::new(),
            error: Some(format!("device config error: {e}")),
        },
    }
}

fn open_capture(
    config: &VoiceConfig,
    mut on_event: impl FnMut(AudioEvent) + Send + 'static,
) -> Result<(cpal::Stream, Arc<SharedFeed>), String> {
    let (device, _label) = resolve_input_device(config.device.as_deref())?;

    let supported = device
        .default_input_config()
        .map_err(|e| format!("device config: {e}"))?;
    let in_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let sample_format = supported.sample_format();

    let feed = Arc::new(SharedFeed {
        segmenter: Mutex::new(
            Segmenter::new(config.vad_threshold)
                .with_partial_every((config.partial_window_ms / 30) as usize),
        ),
        leftover: Mutex::new(Vec::new()),
        level: AtomicU32::new(0),
        agc_peak: AtomicU32::new(0),
        last_gain: AtomicU32::new(0),
    });

    let (seg_tx, seg_rx) = mpsc::channel::<AudioEvent>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    // Worker: forward completed segments to the consumer until stop.
    std::thread::spawn(move || {
        loop {
            match seg_rx.recv_timeout(std::time::Duration::from_millis(300)) {
                Ok(ev) => on_event(ev),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if stop_rx.try_recv().is_ok() {
                break;
            }
        }
    });

    let err_fn = move |e| eprintln!("audio stream error: {e}");
    let feed_cb = Arc::clone(&feed);

    let stream = match sample_format {
        cpal::SampleFormat::F32 => build_stream::<f32>(&device, &supported.into(), feed_cb, seg_tx, in_rate, channels, err_fn),
        cpal::SampleFormat::I16 => build_stream::<i16>(&device, &supported.into(), feed_cb, seg_tx, in_rate, channels, err_fn),
        cpal::SampleFormat::U8 => build_stream::<u8>(&device, &supported.into(), feed_cb, seg_tx, in_rate, channels, err_fn),
        other => return Err(format!("unsupported sample format: {other:?}")),
    }
    .map_err(|e| format!("open capture stream: {e}"))?;

    stream.play().map_err(|e| format!("start capture: {e}"))?;

    Ok((stream, Arc::clone(&feed)))
}

#[allow(clippy::too_many_arguments)]
fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    feed: Arc<SharedFeed>,
    seg_tx: mpsc::Sender<AudioEvent>,
    in_rate: u32,
    channels: usize,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mono: Vec<f32> = data
                .iter()
                .map(|s| <f32 as cpal::FromSample<T>>::from_sample_(*s))
                .collect();
            let mono = mix_to_mono(&mono, channels);
            let mono16 = resample_to_16k(&mono, in_rate);

            // Voice detection runs on RAW audio so the energy gate compares
            // against the room's true noise floor. Boosting before the gate
            // would amplify the noise floor past every threshold on the
            // slider (the pre-fix behavior: continuous false "speech", CPU
            // burned transcribing noise, real speech buried in mega-segments).
            // Gain is tracked here but applied only to completed segments.
            let chunk_peak = mono16.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let raw_rms =
                (mono16.iter().map(|s| s * s).sum::<f32>() / mono16.len().max(1) as f32).sqrt();
            {
                let mut peak = f32::from_bits(feed.agc_peak.load(Ordering::Relaxed));
                peak = (peak.max(chunk_peak)) * 0.999;
                feed.agc_peak.store(peak.to_bits(), Ordering::Relaxed);
                let gain = if peak > 0.0008 {
                    (0.70 / peak).min(60.0)
                } else {
                    1.0
                };
                feed.last_gain.store(gain.to_bits(), Ordering::Relaxed);
                // level meter shows the boosted view (bar moves on speech)
                let shown = (raw_rms * gain).min(1.0);
                feed.level.store(shown.to_bits(), Ordering::Relaxed);
            }

            // buffer into 30 ms frames and feed the segmenter
            let mut leftover = feed.leftover.lock();
            leftover.extend_from_slice(&mono16);
            let mut segmenter = feed.segmenter.lock();
            while leftover.len() >= FRAME {
                let frame: Vec<f32> = leftover.drain(..FRAME).collect();
                match segmenter.feed(&frame) {
                    FeedOutcome::Nothing => {}
                    FeedOutcome::Partial(mut buf) => {
                        agc_boost_segment(&mut buf);
                        let _ = seg_tx.send(AudioEvent::Partial(buf));
                    }
                    FeedOutcome::Final(mut seg) => {
                        agc_boost_segment(&mut seg);
                        let _ = seg_tx.send(AudioEvent::Final(seg));
                    }
                }
            }
        },
        err_fn,
        None,
    )
}

/// Collect the current input level (for level meters).
pub fn latest_level(feed: &SharedFeed) -> f32 {
    f32::from_bits(feed.level.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// 1 s of 44.1 kHz audio becomes 1 s of 16 kHz audio.
    #[test]
    fn resampler_output_length() {
        let out = resample_to_16k(&vec![0.0; 44_100], 44_100);
        assert!((out.len() as i64 - 16_000).abs() < 5, "len {}", out.len());
        assert_eq!(resample_to_16k(&vec![0.1; 100], 16_000).len(), 100);
    }

    /// A speech-band tone (440 Hz) passes through at full amplitude.
    #[test]
    fn resampler_keeps_speech_band() {
        let input: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let out = resample_to_16k(&input, 44_100);
        // skip edges (kernel ramps), measure the middle
        let mid = &out[4_000..12_000];
        let r = rms(mid);
        assert!(r > 0.32 && r < 0.38, "440 Hz RMS {r} should be ~0.354");
    }

    /// A tone above the 8 kHz target Nyquist must be rejected, not aliased
    /// into the speech band (the old linear resampler passed it through).
    #[test]
    fn resampler_rejects_above_nyquist() {
        let input: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 12_000.0 * i as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let out = resample_to_16k(&input, 44_100);
        let mid = &out[4_000..12_000];
        let r = rms(mid);
        assert!(r < 0.03, "12 kHz RMS {r} should be strongly attenuated");
    }

    /// The gate learns the room: after settling on a noise floor, audio
    /// below floor×2.5 never triggers (even if above the configured
    /// threshold), while clear speech above it does.
    #[test]
    fn segmenter_adapts_to_noise_floor() {
        let mut s = Segmenter::new(0.001); // very sensitive setting
        let noise = vec![0.02f32; FRAME]; // constant "room" at RMS 0.02
        for _ in 0..66 {
            assert_eq!(s.feed(&noise), FeedOutcome::Nothing, "room noise must not trigger");
        }
        // 0.045 is above the 0.001 threshold but below floor×2.5 (0.05).
        let soft = vec![0.045f32; FRAME];
        for _ in 0..60 {
            assert_eq!(s.feed(&soft), FeedOutcome::Nothing, "below adaptive floor must not trigger");
        }
        // Clear speech closes a segment after the hangover.
        let loud = vec![0.3f32; FRAME];
        for _ in 0..10 {
            s.feed(&loud);
        }
        let mut seg = None;
        for _ in 0..30 {
            if let FeedOutcome::Final(x) = s.feed(&noise) {
                seg = Some(x);
                break;
            }
        }
        let seg = seg.expect("speech above floor must produce a segment");
        assert!(seg.len() >= 10 * FRAME, "segment keeps all speech frames");
    }

    /// Listening that starts in the middle of a song still hears it, but
    /// steady noise, also one that starts later, stays noise.
    #[test]
    fn segmenter_hears_music_that_was_already_playing() {
        let mut seed = 1u32;
        let mut frame = |level: f32| -> Vec<f32> {
            (0..FRAME)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * level * 1.73
                })
                .collect()
        };
        let mut heard = |level: &dyn Fn(usize) -> f32| {
            let mut s = Segmenter::new(0.015);
            (0..800).any(|i| s.feed(&frame(level(i))) != FeedOutcome::Nothing)
        };
        assert!(heard(&|i| 0.12 * (1.0 + 0.2 * (i as f32 / 12.0).sin())), "music");
        assert!(!heard(&|_| 0.12), "steady noise");
        assert!(!heard(&|i| if i < 300 { 0.05 } else { 0.1 }), "noise that gets louder");
        assert!(!heard(&|i| 0.01 * (1.0 + 0.2 * (i as f32 / 12.0).sin())), "faint sounds");
    }

    /// Partials: while speech continues, a rolling snapshot is emitted every
    /// `partial_every` frames; the Final still contains everything.
    #[test]
    fn segmenter_emits_rolling_partials() {
        let mut s = Segmenter::new(0.015).with_partial_every(10);
        let quiet = vec![0.001f32; FRAME];
        for _ in 0..40 {
            s.feed(&quiet); // calibration + settle
        }
        let speech = vec![0.4f32; FRAME];
        let mut partials = 0usize;
        for _ in 0..25 {
            if let FeedOutcome::Partial(buf) = s.feed(&speech) {
                partials += 1;
                assert!(!buf.is_empty());
            }
        }
        assert_eq!(partials, 2, "25 speech frames with a 10-frame window → 2 partials");
        let mut final_len = 0;
        for _ in 0..40 {
            if let FeedOutcome::Final(buf) = s.feed(&quiet) {
                final_len = buf.len();
                break;
            }
        }
        assert!(final_len >= 25 * FRAME, "final keeps the whole utterance");
    }

    /// Short but clear utterances (~0.25 s) are kept, not silently dropped.
    #[test]
    fn segmenter_keeps_short_calls() {
        let mut s = Segmenter::new(0.015);
        let quiet = vec![0.001f32; FRAME];
        for _ in 0..40 {
            s.feed(&quiet); // settle the floor low
        }
        let speech = vec![0.4f32; FRAME];
        for _ in 0..MIN_SPEECH_FRAMES {
            s.feed(&speech);
        }
        let mut seg = None;
        for _ in 0..40 {
            if let FeedOutcome::Final(x) = s.feed(&quiet) {
                seg = Some(x);
                break;
            }
        }
        assert!(seg.is_some(), "{} speech frames must complete a segment", MIN_SPEECH_FRAMES);
    }

    /// A quiet speech segment is amplified toward whisper's healthy input
    /// level; a near-silent one is left alone (no noise multiplication).
    #[test]
    fn agc_boosts_quiet_segments_only() {
        let mut quiet = vec![0.01f32; 4800];
        agc_boost_segment(&mut quiet);
        let peak = quiet.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.5 && peak <= 0.71, "peak should be ~0.7, got {peak}");

        let mut silent = vec![0.0001f32; 4800];
        agc_boost_segment(&mut silent);
        assert!(silent.iter().all(|x| x.abs() <= 0.0001));
    }

    /// VoiceConfig.validate clamps every tunable into a sane range.
    #[test]
    fn voice_config_clamps() {
        let mut c = VoiceConfig {
            vad_threshold: 5.0,
            partial_window_ms: 100,
            ..Default::default()
        };
        c.validate();
        assert_eq!(c.vad_threshold, 0.1);
        assert_eq!(c.partial_window_ms, 1200);
        c.partial_window_ms = 9000;
        c.validate();
        assert_eq!(c.partial_window_ms, 4000);
    }

    /// Long utterances are trimmed to the partial tail; short ones pass
    /// through whole.
    #[test]
    fn partial_tail_trims_to_cap() {
        assert_eq!(partial_tail(vec![1.0; 100]).len(), 100);
        let long = vec![0.5f32; PARTIAL_TAIL_SAMPLES + 50_000];
        let out = partial_tail(long);
        assert_eq!(out.len(), PARTIAL_TAIL_SAMPLES);
        assert!(out.first().is_some_and(|x| *x == 0.5));
    }

    /// A saved device name from another PC must fall back to the system
    /// default instead of hard-failing capture (PC-to-PC transfer case).
    #[test]
    fn missing_saved_device_falls_back_to_default() {
        let host = cpal::platform::default_host();
        if host.default_input_device().is_none() {
            return; // machine has no input device at all — nothing to fall back to
        }
        let cfg = VoiceConfig {
            device: Some("Definitely Not A Real Device (bogus)".into()),
            ..Default::default()
        };
        let d = describe_capture(&cfg);
        assert!(d.device.starts_with("System default input"), "label: {}", d.device);
        assert!(d.device.contains("not found"), "label should name the missing device: {}", d.device);
        assert_ne!(d.error.as_deref(), Some("input device not found"));
    }
}
