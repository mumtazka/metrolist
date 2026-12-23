# Compose Material Rounded glyphs

These 24 × 24 vector paths are from the locally installed JetBrains Compose 1.7.3
dependencies used by the Kotlin desktop client:
`org.jetbrains.compose.material:material-icons-core-desktop:1.7.3` and
`org.jetbrains.compose.material:material-icons-extended-desktop:1.7.3`.

The Material icon artwork is by Google and Android Open Source Project
contributors, licensed under Apache-2.0. See the full license in
`LICENSE-APACHE` and [Google's Material Design icons](https://github.com/google/material-design-icons).
The Rust application code is not relicensed by these bundled assets.

`svg-paths.json` records the exact class names and path commands extracted from
those JARs (relative coordinates and curvature preserved). The matching
`alpha.base64` is the antialiased 48 × 48 px raster of each 24 × 24 viewBox, in an
8 × 5 grid ordered by the JSON keys. Paths were rendered with librsvg 2.63.4;
the row-major grayscale alpha was zlib-compressed then base64 encoded.
Egui tints the single atlas locally. The Kotlin AutoMirrored versions use their
original LTR paths in this desktop UI. Rust-exclusive glyphs retain their
existing renderer.

The current atlas uses the Material Symbols paths from upstream Metrolist
commit `8cc50021885581543d0f220e49ceb2114f9666cf`, shared Kotlin icon definitions
(`MetrolistIconsFilled.kt`, `MetrolistIconsOutlined.kt`, `MetrolistIconsRounded.kt`,
and `MetrolistIcons.kt`). `upstream-symbols.json` preserves the source names,
complete paths, and their original viewBoxes; only icons absent upstream keep
the original Compose paths. Regenerate using `tools/regenerate-symbols.py`.
