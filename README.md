# BibleLive

A complete digital church media assistant — desktop-first, offline-first.
Voice-driven Scripture and song detection feeding five independently
controllable display outputs, with the operator always in command.

**Stack:** Tauri 2 · Rust · React + TypeScript · SQLite (FTS5) · vendored whisper.cpp (fully offline speech-to-text)

## What it does

| Page | Capabilities |
|---|---|
| 📚 **Library** | The whole Bible in English (KJV, ASV and WEB), **Asante Twi, Akuapem Twi and Ewe** + 324 public-domain hymns, grouped by church, built in. Read any chapter, or search everything at once (references, quotations, lyric lines). Import your own songs and documents (.txt / .md / .docx, and OpenLyrics / OpenSong .xml) with license tracking; copyrighted imports are automatically marked private. Make custom slides, revealed all at once or one line at a time. |
| 🖼 **Displays** | Five independent displays, each with its own fullscreen output window on any monitor. Scripture, lyrics, slides, pictures and video, with per-display fonts, colors, backgrounds and transitions (auto-fit — nothing overflows on any screen). **Same as display N** makes one display copy another while keeping its own monitor and look; **Speaker’s view of display N** gives the preacher the same text with what comes next and a clock. Two Bible versions side by side, automatic advance, Auto / Manual / Lock control, true previews, saved looks and saved layouts. |
| 🎙 **Voice** | Fully offline speech-to-text via a vendored whisper.cpp build (no cloud, no data leaving the PC). Microphone/mixer/Bluetooth sources, speech-only vs mixed-church-audio modes, automatic gain control for quiet microphones, live input-level meter and a running transcript, with the scripture it hears beside it. The microphone test and diagnostics report are in Settings. |
| 🎛 **Live Service** | The operator's control room: a large preview of the active display with Previous / Next / Blank, scripture heard, a service queue, announcements, phone access, named service sessions with a timer and an automatic log, and **Blank all displays**. |
| 📱 **Phones** | Nothing to install: phones on the same Wi-Fi open the address (or QR code) shown under Live Service → Phones and sign in with a PIN. See below. |
| ⚙ **Settings** | Sound and speech, microphone test, displays, library, backup and restore, about. |

**Intelligence (local-only):** detects spoken Bible references in natural
forms — "John 3:16", "John chapter three verse sixteen", "First Corinthians
thirteen", verse ranges — plus exact quotations, against the library's
full-text index. The AI only ever *matches* existing content; it never
generates Scripture. Suggestions become display content only through the
Manual → Assisted → Automatic approval chain.

## Phone access

Start it under **Live Service → Phones**. The PC then serves a small web page
on the local network, which works in the browser of any iPhone, Android phone
or tablet. The first start may ask for permission to let phones through the
Windows Firewall.

| PIN | What the phone gets |
|---|---|
| **Admin** (6 digits) | A remote control: choose the active display, Previous / Next / Blank, blank all, find a verse or song and show it, show or ignore heard scripture and songs, announcements, and remove phones |
| **Viewer** (4 digits) | A watch-only copy of the screen, following the active display or one you choose |

Changes on the PC reach phones almost at once. Phones can be removed one at a
time, and new PINs sign everybody out. Traffic is plain HTTP, so use a network
you trust, not a public one.

## Voice recognition models (offline whisper)

The app transcribes with vendored [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
models stored in `%APPDATA%\BibleLive\models\`. **Tiny and Base
ship inside the installer** and are copied there automatically on first run;
Tiny is the default. Small and Medium can be downloaded from the links in
**Settings → Sound and speech** and placed in that models folder.

| Model | File / size | Speed¹ (per sentence) | Accuracy expectation | Real-time needs |
|---|---|---|---|---|
| **Tiny** (bundled, default) | `ggml-tiny.en.bin` · 78 MB | **~0.9 s** | Good on clear speech; may slip on unusual names | Any 4-core PC from 2012 on |
| Base (bundled) | `ggml-base.en.bin` · 148 MB | **~1.7 s** | Better on names and harder audio | 4+ cores |
| Small (optional download) | `ggml-small.en.bin` · 466 MB | ~18 s (est.) | Noticeably better than Base | 6–8 modern cores |
| Medium (optional download) | `ggml-medium.en.bin` · 1.5 GB | ~55 s (est.) | Very good | 8+ fast cores / workstation |
| Large-v3 | `ggml-large-v3.bin` · 3.1 GB | ~110 s (est.) | Best available | GPU only |
| Large-v3-Turbo | `ggml-large-v3-turbo.bin` · 1.6 GB | ~3–4× faster than Large (est.) | Near-Large quality | GPU recommended |

¹ Tiny and Base: measured on a 4-core i5-3550 (2012) with computer-spoken
clips, not a real room. The app uses half the processor's cores. Speed scales roughly with model size × CPU cores; larger entries are
estimates from parameter counts. The current build is CPU-only — GPU
(Vulkan) acceleration can be added later for large models.

**Downloads:** all `ggml-*.bin` files come from the official
[whisper.cpp models repository on Hugging Face](https://huggingface.co/ggerganov/whisper.cpp/tree/main)
(e.g. [`ggml-base.en.bin`](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin),
[`ggml-small.en.bin`](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin)).
The model files are **not stored in this git repository** (GitHub's 100 MB
file limit) — they are gitignored. For a release build, put
`ggml-tiny.en.bin` and `ggml-base.en.bin` in `src-tauri/resources/models/`; the
installer bundles both, and the build fails if either is missing. To install a larger model without rebuilding, download its `.bin`
file and place it in `%APPDATA%\BibleLive\models\`, then select it in Settings.

**Choosing for your hardware:** 2-core PC → Tiny (fast) or Base (accurate,
~4 s wait after you stop speaking). 4+ core PC (typical church desktop) →
Base feels instant. Strong desktop / any discrete GPU → the bigger models
become practical.

## Hotkeys (work system-wide)

| Keys | Action |
|---|---|
| `Ctrl+Alt+1…5` | Select the active display |
| `Ctrl+Alt+→ / ←` | Next / previous verse or stanza on the active display |
| `Ctrl+Alt+B` | Blank / unblank the active display |
| `Ctrl+1…5` (main window) | Switch between the app pages |
| `← / →` (in an output) | Step that display directly |
| `Tab / Shift+Tab` (in an output) | Cycle between open fullscreen outputs |
| `M` (in an output) | Move the output to the next monitor |
| `Esc` (in an output) | Close that output (content stays on its slot) |

## Development

Requires Windows 10/11 x64 with Node.js LTS, Rust (rustup), and
Visual Studio 2022 Build Tools with the **Desktop development with C++**
workload. Full walkthrough for a new machine: [docs/SETUP-NEW-MACHINE.md](docs/SETUP-NEW-MACHINE.md).

```bash
npm install        # frontend dependencies (once)
npx tauri dev      # run the app (first Rust build ~15 min, then ~1 min)
npx tauri build    # release exe + NSIS/MSI installers
npx tauri build --no-bundle   # just the exe
```

On Windows, build the NSIS installer with a clean dependency install and
print its SHA-256 checksum:

```powershell
npm run build:installer
```

Tests (content engine, ordering, importers, reference parser, whisper FFI,
display manager, layouts, phone sign-in):

```bash
cd src-tauri && cargo test --lib    # 55 tests (+2 ignored CPU benchmarks)
```

### Project structure

```
src-tauri/            Rust core
  src/content/        unified content store: SQLite + FTS5, seeds, importers
  src/audio/          cpal capture, mono mixdown, resample, AGC, VAD segmenter
  src/stt/            whisper.cpp FFI via a tiny C shim (shim/bl_shim.c)
  src/intelligence/   Bible reference parser + quote matching + suggestions
  src/display/        5-slot display manager, styles, profiles, event bus
  src/companion/      phone access: LAN web server, PINs, phone pages
  src/session/        service state, listen modes, suggestion queue
  whisper-cpp/        vendored whisper.cpp v1.7.5 (built by build.rs via CMake)
src/                  React + TypeScript UI (library / display / voice / live / settings)
resources/            bundled KJV JSON + public-domain hymns
release/              (gitignored) all-in-one distribution packages
docs/                 architecture, decisions, roadmap, install guides
```

## Installing on another PC

Download the Windows installer from
[GitHub Releases](https://github.com/brwngld/BibleLive/releases/latest). Installers are published
there, not committed to this repository: with both voice models inside they can
exceed GitHub's 100 MB file limit.

Everything a church PC needs is inside the installers produced by:

```bash
npx tauri build        # NSIS setup + MSI under src-tauri/target/release/bundle/
```

The installer carries the app, both voice models (Base + Tiny, copied into
`%APPDATA%\BibleLive\models\` automatically on first launch), and the full
bundled Bible and hymn library — no internet, downloads, or manual file copying on
the target PC. `make_portable_zip.py` still produces a portable *source*
copy for development machines.

Details: [docs/INSTALL.md](docs/INSTALL.md) and the user manual
([BibleLive-User-Manual.pdf](BibleLive-User-Manual.pdf)).

The app is self-contained (static CRT) — no VC++ redistributable, no
internet required. Crashes (if any ever occur) are logged to
`%APPDATA%\BibleLive\crash.log` / `panic.log`, and
**Settings → Microphone test** can produce a full audio-path report.

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — full architecture spec
- [docs/DECISIONS.md](docs/DECISIONS.md) — decision log from planning
- [docs/ROADMAP.md](docs/ROADMAP.md) — milestones M0–M6+
- [docs/INSTALL.md](docs/INSTALL.md) — installing on church PCs
- [docs/SETUP-NEW-MACHINE.md](docs/SETUP-NEW-MACHINE.md) — dev environment setup
- [BibleLive-User-Manual.pdf](BibleLive-User-Manual.pdf) — end-user manual

## Status

**Version 0.2.0, in development.** Milestones M0–M5 are complete (content,
displays, voice, intelligence, live service control), along with phone access.
The installer on GitHub Releases is still 0.1.0.

New since 0.1.0:

- A new look on every page and on the phone pages
- Separate admin and viewer PINs for phones, with almost instant updates
- "Same as display N", so two screens can show the same thing
- A speaker’s view for the preacher: the text on display, what comes next and a clock
- Search on the admin’s phone: type "John 3 16", a title or some words, then show it
- Only one copy of the app runs at a time, and outputs open faster
- Library fixes: Delete works, and search results open the right chapter

Next: an Android app, phone-as-microphone, PDF import, cloud options. See
[docs/ROADMAP.md](docs/ROADMAP.md).

## Bible texts

KJV, ASV and WEB are in the public domain.

The Asante Twi and Akuapem Twi Bibles are © 1996, 2020 Biblica, Inc., and the
Ewe Bible is © 1988, 2006, 2020 Biblica, Inc. They are used under the
[Creative Commons Attribution-ShareAlike 4.0 licence](https://creativecommons.org/licenses/by-sa/4.0/),
which also covers the files `resources/twi-asante.json`, `resources/twi-akuapem.json`
and `resources/ewe.json`. Changes: headings, introductions, footnotes and
cross-references are left out, and Ewe book numbers are shown first ("1 Yohanes").
The original work by Biblica, Inc. is available for free at www.biblica.com and
open.bible. The files were made from the USFM downloads on eBible.org with
`scripts/usfm_to_json.py`.

## Hymns

The 324 hymns in `resources/hymns.json` are old enough to be in the public
domain: everyone known to have written or translated the words had died by 1955.
The texts come from the [Open Hymnal Project](http://openhymnal.org) and from
Wikisource's copy of *The Army and Navy Hymnal* (1920), with spelling and
printing slips corrected. The Methodist and Presbyterian groups follow the
Methodist Hymn-Book of 1904 and the Church Hymnary of 1902.

## Fonts

Andika, Charis SIL, Fira Sans, Gentium Book Plus, Montserrat, Noto Sans and
Noto Serif come with the app, unchanged, under the
[SIL Open Font License 1.1](https://openfontlicense.org). Each one's copyright and
licence is beside it in `public/fonts`. The other fonts in the menu are the ones
already on the PC.
