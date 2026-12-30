# Installing BibleLive on another PC

## What you need

Download the installer from
[GitHub Releases](https://github.com/brwngld/BibleLive/releases/latest) (or build it, see below)
and copy it to a USB drive or shared folder:

| File | Size | Required? |
|---|---|---|
| `src-tauri/target/release/bundle/nsis/BibleLive_<version>_x64-setup.exe` | ~204 MB | ✅ This is the installer |
| `ggml-tiny.en.bin` | ~78 MB | Bundled in the installer; enables offline voice features |
| `ggml-base.en.bin` | ~148 MB | Bundled in the installer; more accurate voice recognition |

## Requirements on the target PC

- Windows 10 or 11, 64-bit
- **Nothing else.** The app is fully self-contained: the user interface,
  Bibles (KJV, ASV, WEB, Asante Twi, Akuapem Twi, Ewe), hymn collection, SQLite database, and the Whisper speech engine
  are all built into the exe. No Visual C++ redistributable, no .NET, no
  internet connection needed.
- **WebView2 Runtime** — already built into up-to-date Windows 10/11. If the
  PC is very old/offline and missing it, the installer downloads it
  automatically (needs internet once) or grab the offline "WebView2 Runtime
  Evergreen Standalone" installer from Microsoft's site and run it first.

## Install steps

1. Copy `BibleLive_<version>_x64-setup.exe` to the target PC and run it.
2. Follow the installer (choose per-user or all-users). A desktop shortcut
   is created.
3. Launch BibleLive — the Bible (KJV, ASV, WEB, Asante Twi, Akuapem Twi and Ewe) and 324 public-domain hymns are
   seeded automatically on first start.

## Voice (speech-to-text) on the target PC

Tiny and Base are included and installed automatically; select Base in
**Settings → Sound and speech** for better accuracy. For higher accuracy still,
download Small or Medium from the model links in **Settings → Sound and speech**.
Put the downloaded `.bin` file in `%APPDATA%\BibleLive\models\` and select
that model in Settings.

The bundled Tiny model is the default. Larger models use more disk space and
may run slowly on older PCs.

## What is NOT transferred

- Imported documents/songs you added yourself (they live in the church's
  database at `%APPDATA%\BibleLive\biblelive.db`) — copy `biblelive.db` to
  the same location on the target PC to clone the library.
- Display profiles/styles (also in the database, travels with it).

## Rebuilding after code changes

```bash
npx tauri build          # installers in src-tauri/target/release/bundle/
npx tauri build --no-bundle   # just the raw exe (development use)
```

The installer is ~204 MB, mostly the two bundled voice models.
