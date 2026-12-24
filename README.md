<p align="center"><img src="desktop/src/jvmMain/resources/icon.png" width="104" alt="Metrolist desktop icon"></p>

<h1 align="center">Metrolist Desktop</h1>
<p align="center"><strong>Your music, on your desktop.</strong></p>
<p align="center">A native Rust YouTube Music client with Material-inspired design, expressive playback, and desktop-native customization.</p>
<p align="center">
  <a href="https://github.com/mumtazka/metrolist/releases">Releases</a> ·
  <a href="#features">Features</a> ·
  <a href="#run-metrolist-desktop-in-rust">Build</a> ·
  <a href="https://github.com/mumtazka/metrolist/issues">Report an issue</a>
</p>
<p align="center"><code>Rust / egui</code> <code>libmpv</code> <code>Linux & Windows</code> <code>GPL-3.0</code></p>

<p align="center"><img src="docs/readme/home.webp" alt="Metrolist Rust home screen with its Material-inspired navigation" width="100%"></p>
<p align="center"><sub>Native Rust preview with synthetic QA content; artwork and tracks in a live session will differ.</sub></p>

> **Unofficial desktop project.** Inspired by [Metrolist](https://github.com/MetrolistGroup/Metrolist) and its Kotlin/Compose UI. This is not affiliated with, endorsed by, or supported by MetrolistGroup. Report desktop-specific issues here, not to the upstream Android project.

## Features

| Music | Desktop experience |
| --- | --- |
| YouTube Music home, search and browsing | Material-inspired interface, dynamic color and light/dark themes |
| Local files, playlists, liked songs and offline cache | Canvas and Stage layouts, custom font and UI scale |
| Queue, repeat, shuffle, media controls | Floating player, keyboard shortcuts, adaptive lyrics/queue drawers |
| In-app synchronized lyrics and seekable lines | Wallpaper lyrics and CAVA visualizer, End-4/Hyprland integration |
| Listen Together and optional Google sign-in | Responsive window layouts and motion |

<p align="center">
  <img src="docs/readme/lyrics-queue.webp" width="100%" alt="Queue and lyrics shown simultaneously beside the main music page">
  <img src="docs/readme/settings.webp" width="100%" alt="Categorized Material-inspired settings page">
</p>
<p align="center"><sub>Native QA screenshots: adaptive player panels and categorized settings. Data is synthetic.</sub></p>

## Choose a build

The Rust client is the primary native desktop implementation. The Kotlin/Compose desktop project remains in the repository for comparison, migration and existing features. Check [Releases](https://github.com/mumtazka/metrolist/releases) for packaged builds when available, or build from source.

**Current candidate:** the redesigned Rust UI was tested on Linux using an isolated X11 display, including window resize, queue reorder, theme switching, settings search and lyrics/queue panels. Forty-one offline/local-player tests passed. Windows physical testing, live streaming, live lyrics and Wayland wallpaper tests remain pending. This does not establish pixel-perfect parity or guarantee every platform integration.

## Run Metrolist Desktop in Rust

Requires a current Rust toolchain for edition 2024, a native desktop environment, and matching-architecture libmpv (`libmpv.so.2` on Linux, `mpv-2.dll` on Windows). Install `yt-dlp` on PATH for YouTube playback. Additional platform dependencies may be needed.

```bash
git clone https://github.com/mumtazka/metrolist.git
cd metrolist
cargo run --locked --release --manifest-path desktop-rust/Cargo.toml
```

On Linux, `./desktop-rust/build.sh run` also builds and launches the app (it cleans previous package release artifacts first). Run `./desktop-rust/build.sh` to build without launching. A local audio path or drag-and-drop file can be used for playback. The same Cargo command is suitable for a Windows terminal. For a portable Windows package, place the matching-architecture `mpv-2.dll` alongside `metrolist-desktop.exe` (or on PATH); libmpv is required for playback. `yt-dlp` is needed for supported online stream extraction, not local playback.

### Quick controls

| Shortcut | Action |
| --- | --- |
| Ctrl+K / Cmd+K | Focus search |
| Space | Play/pause outside text fields |
| Q | Open/close queue |
| L | Open/close lyrics |

Click a synchronized lyric line to seek when line timings are available. LRCLIB supplies lyric timings; availability depends on the track.

### Desktop-native customization

Under **Settings → Desktop widgets**, enable wallpaper lyrics, the CAVA wallpaper visualizer, or the floating player. Install `cava` (Linux) or `cava.exe` (Windows) on PATH for system audio visualizing.

- Linux: wallpaper widgets need a Wayland compositor supporting wlr-layer-shell, such as Hyprland, and Quickshell. End-4 settings can be imported without modifying the original configuration.
- Windows: wallpaper widgets use Explorer's wallpaper layer; CAVA can use WASAPI loopback. `cava.exe` is optional for the visualizer, is not bundled by Cargo, and must be on PATH (or in the launcher's application directory if it adds that directory to PATH). If it is missing, the visualizer reports a CAVA status error; other playback and UI features remain available. Actual wallpaper-layer behavior requires physical Windows verification.
- The floating player is independent of wallpaper widgets. Position, font, colors and other controls are configurable.

### Google account (optional)

Sign-in uses the user's own Google Desktop OAuth configuration and read-only YouTube Data API access. Set `METROLIST_GOOGLE_OAUTH_CONFIG` to a JSON credentials file or place it at `~/.metrolist/google-oauth-client.json`. Keep credentials outside Git. Tokens remain in memory for the current session; they are not sent to the legacy YouTube Music endpoints.

Enable YouTube Data API v3, configure an external audience/test users and create a Desktop app OAuth client for development. A publicly distributed production client requires its own appropriate OAuth verification and privacy documentation.

## Kotlin desktop reference

Requires JDK 21+, mpv on PATH and a working desktop environment.

```bash
./gradlew :desktop:compileKotlinJvm
./gradlew :desktop:run
```

## Repository and tests

```text
desktop-rust/   Native Rust application
desktop/        Kotlin / Compose desktop application
shared/         Shared Kotlin models, services and logic
innertube/      YouTube Music data access layer
download-site/  Download website
```

```sh
cargo test --locked --manifest-path desktop-rust/Cargo.toml
cargo test --locked --manifest-path desktop-rust/Cargo.toml player::tests -- --ignored
```

The second command needs local libmpv. Other ignored tests require live services or Wayland; run them separately in an appropriate environment.

## Contributing

Feedback is welcome, especially reproducible playback, layout, packaging and platform-specific issues. Include the app revision, operating system, screen size and relevant logs (remove credentials and account details). Keep PRs focused and describe the tests performed.

Metrolist Desktop is maintained by [@mumtazka](https://github.com/mumtazka). Thanks to the upstream Metrolist contributors for their work and design inspiration. Licensed under [GPL-3.0](LICENSE).
