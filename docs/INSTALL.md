# Installing BibleLive on another PC

## What you need

Copy these to a USB drive or shared folder:

| File | Size | Required? |
|---|---|---|
| `src-tauri/target/release/bundle/nsis/BibleLive_0.1.0_x64-setup.exe` | ~5 MB | ✅ This is the installer |
| `ggml-tiny.en.bin` | ~78 MB | Bundled in the installer; enables offline voice features |

## Requirements on the target PC

- Windows 10 or 11, 64-bit
- **Nothing else.** The app is fully self-contained: the user interface,
  KJV Bible, hymn collection, SQLite database, and the Whisper speech engine
  are all built into the exe. No Visual C++ redistributable, no .NET, no
  internet connection needed.
- **WebView2 Runtime** — already built into up-to-date Windows 10/11. If the
  PC is very old/offline and missing it, the installer downloads it
  automatically (needs internet once) or grab the offline "WebView2 Runtime
  Evergreen Standalone" installer from Microsoft's site and run it first.

## Install steps

1. Copy `BibleLive_0.1.0_x64-setup.exe` to the target PC and run it.
2. Follow the installer (choose per-user or all-users). A desktop shortcut
   is created.
3. Launch BibleLive — the KJV (66 books) and 12 public-domain hymns are
   seeded automatically on first start.

## Voice (speech-to-text) on the target PC

Tiny is included and installed automatically. For higher accuracy, download
Base, Small, or Medium from the model links in **Settings → Audio & Voice**.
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

The installer compresses the 19 MB app down to ~5 MB.
