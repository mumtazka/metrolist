# Metrolist Desktop

Metrolist Desktop is a community-built YouTube Music client for desktop platforms. The native Rust application uses egui and libmpv. The original Kotlin/Compose application is available for features still being migrated.

> **Unofficial project:** This repository is independent from the upstream Metrolist Android project. It is **not maintained, endorsed, or officially supported by Metrolist or MetrolistGroup**. Please do not report desktop issues to the upstream Android project.

## Why this project exists

The goal is to give Metrolist a focused desktop experience while keeping the codebase approachable for contributors. The project is evolving, and there is plenty of room to improve the UI, playback reliability, search, packaging, and cross-platform support.

## Current highlights

- Native desktop UI built with Compose Multiplatform
- YouTube Music search, playback, queues, lyrics, and playlists
- Desktop media controls and native platform integrations
- Listen Together support
- Shared networking and YouTube Music data layers

## Project structure

```text
desktop/   Desktop application and platform integrations
shared/    Shared models, services, and application logic
innertube/ YouTube Music API and data access layer
```

## Run Metrolist Desktop in Rust

The Rust application includes a sectioned Home and Search, YouTube artist, album and playlist browsing, local playlists, offline downloads, a local audio library, playback queue, liked songs, in-app lyrics, a floating player, and Google OAuth for YouTube playlists. On first run it reads existing Kotlin playlists and download metadata. Cached shows audio saved automatically from eligible streams alongside the existing Kotlin cache. The Rust cache limit can be set in Settings. Listen Together remains available in the Kotlin build.

In the Rust app, open **Settings → Desktop Playback Widgets → CAVA wallpaper visualizer** to draw the system audio spectrum behind app windows. Install `cava` on Linux or `cava.exe` on Windows and make it available on PATH. Linux requires a Wayland compositor with wlr-layer-shell support, such as Hyprland. Windows uses the Explorer wallpaper layer. The Linux settings can import bar dimensions, opacity and fullscreen behavior from End-4.

Enable **Settings → Desktop Playback Widgets → Wallpaper lyrics** to show the previous, current, and next line on the desktop. The widget and in-app lyrics share Metrolist's playback clock and use LRCLIB word timings when available. Move the wallpaper lyrics by dragging them or by using the position preview in Settings. On End-4, the Linux settings can import the saved position and enable state.

Run from the repository root:

```sh
./desktop-rust/build.sh run
```

Use `./desktop-rust/build.sh` to compile without launching. Both commands clean the previous Metrolist release artifacts before compiling and reuse compiled dependencies. The script defaults to two build jobs. Set `CARGO_BUILD_JOBS=1` for lower peak memory.

Playback loads libmpv at runtime (`libmpv.so.2` on Linux or `mpv-2.dll` on Windows). Use a matching architecture and install `yt-dlp` on PATH for YouTube playback. Local audio can be opened by path or by dropping a file into the window.

Use `Ctrl+K` (`⌘K` on macOS) to focus search and `Space` to play or pause when a text field is unfocused. The desktop media controls also expose play, pause, next, previous and stop. Open lyrics from the microphone button in the player bar. Clicking a timed line seeks to it. Lyrics use line timestamps from LRCLIB when available.

For browser sign-in, point `METROLIST_GOOGLE_OAUTH_CONFIG` to your Google Desktop OAuth JSON or place it in `~/.metrolist/google-oauth-client.json`. Keep this file outside Git. The Google session is held in memory.

Run unit tests with `cargo test --locked --manifest-path desktop-rust/Cargo.toml`. Add `-- --include-ignored` to also run the local audio test on a machine with libmpv installed.

## Run the Kotlin desktop application

### Requirements

- JDK 21 or newer
- A working desktop environment
- `mpv` installed and available on your `PATH`

### Build

```bash
git clone https://github.com/mumtazka/metrolist.git
cd metrolist
./gradlew :desktop:compileKotlinJvm
```

To run the application from Gradle:

```bash
./gradlew :desktop:run
```

## Google sign-in with YouTube Data API

**Sign In** opens Google in the default browser. After consent, a loopback callback returns the authorization code to Metrolist. The app uses the read-only YouTube scope to show the connected channel and its playlists, including private playlists. Google credentials and OAuth tokens are never used by the legacy YouTube Music endpoints. OAuth tokens are kept in memory for the current app session.

For development, enable YouTube Data API v3 in a Google Cloud project, configure the external audience and test users, then create a **Desktop app** OAuth client. Put the downloaded credentials JSON at `~/.metrolist/google-oauth-client.json`, or set `METROLIST_GOOGLE_OAUTH_CONFIG` to its local path. Keep that file outside the repository. The app uses a random loopback port and does not require a hosted callback.

For a public release, use a separate production Google Cloud project. Configure the homepage, privacy policy and audience, then complete the applicable Google OAuth verification before distributing production credentials with a release. Building the source does not deploy or verify an OAuth project.

## Desktop playback widgets

The **Wallpaper lyrics** and **Wallpaper visualizer** switches place the widgets below application windows. On Linux this requires a Wayland compositor with layer-shell and `quickshell` on PATH. **Import End-4 wallpaper settings** reads the existing illogical-impulse configuration without writing to it. The Wayland layer also uses End-4's generated palette and lyric font when present.

On Windows the wallpaper widgets use Explorer's WorkerW window. The visualizer can read system output from CAVA on PATH, including Windows WASAPI loopback. Disable **Use CAVA system audio** to use Metrolist playback only. The floating player remains available independently of the wallpaper layer.

## Contributing

Contributions are very welcome. Whether you want to fix a bug, improve the desktop UX, add tests, polish a platform integration, or help with documentation, your work can make this project better.

Good places to start:

- Improve playback and queue reliability
- Refine search results and ranking
- Test Listen Together across different networks
- Improve Windows, macOS, and Linux packaging
- Add automated tests and developer tooling
- Polish accessibility, keyboard shortcuts, and responsive layouts

### Suggested workflow

1. Open an issue or check the existing issues before starting a large change.
2. Create a focused branch from `main`.
3. Keep changes small and explain the reason behind them.
4. Run `./gradlew :desktop:compileKotlinJvm` before opening a pull request.
5. Open a pull request with a clear description and testing notes.

If you are unsure where to begin, open an issue and say what you would like to work on. Small improvements are valuable too.

## Community and project status

**Current maintainer:** [@mumtazka](https://github.com/mumtazka)

This desktop fork is currently maintained by one person and is open to contributors. It is not a commercial product, and features may change as the project develops. Please be respectful, provide reproducible bug reports, and mention your operating system when reporting desktop-specific issues.

## License

See [LICENSE](LICENSE) for the license terms.
