# Third-party dependencies

## デスクトップ（Linux / macOS / Windows、Rust）アプリ

| Dependency | License | Source |
|---|---|---|
| egui / egui-winit 0.36 | MIT OR Apache-2.0 | https://github.com/emilk/egui/tree/0.36.1 |
| winit 0.30 | Apache-2.0 | https://github.com/rust-windowing/winit |
| softbuffer 0.4 | MIT OR Apache-2.0 | https://github.com/rust-windowing/softbuffer |
| memmap2 0.9 | MIT OR Apache-2.0 | https://github.com/RazrFalcon/memmap2-rs |
| libloading 0.8 | ISC | https://github.com/nagisa/rust_libloading |
| CPAL 0.16 (macOS / Windows) | Apache-2.0 | https://github.com/RustAudio/cpal |
| rfd 0.15 (macOS / Windows) | MIT | https://github.com/PolyMeilex/rfd |
| command-group 5 (Windows) | Apache-2.0 OR MIT | https://github.com/watchexec/command-group |
| pcre2 / pcre2-sys 0.2 (macOS / Windows) | Unlicense OR MIT | https://github.com/BurntSushi/rust-pcre2 |
| PCRE2 | BSD-3-Clause | https://github.com/PCRE2Project/pcre2 |
| wayland-client / wayland-backend 0.31 / 0.3 | MIT | https://github.com/Smithay/wayland-rs |
| raw-window-handle 0.6 | MIT OR Apache-2.0 OR Zlib | https://github.com/rust-windowing/raw-window-handle |
| zune-jpeg / zune-core 0.5 | MIT OR Apache-2.0 OR Zlib | https://github.com/etemesi254/zune-image |
| serde 1 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json 1 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| rand 0.10 | MIT OR Apache-2.0 OR Zlib | https://github.com/rust-random/rand |
| url 2 | MIT OR Apache-2.0 | https://github.com/servo/rust-url |
| libc 0.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/libc |
| libopus (dynamically loaded, not bundled) | BSD-3-Clause | https://opus-codec.org/ |
| alsa-lib / libpulse-simple (dynamically loaded, not bundled) | LGPL-2.1-or-later | https://www.alsa-project.org/ |
| mpv (optional external fallback, not bundled) | GPL-2.0-or-later or LGPL-2.1-or-later, depending on build | https://github.com/mpv-player/mpv |
| yt-dlp (external, not bundled) | Unlicense; distributions may include differently licensed dependencies | https://github.com/yt-dlp/yt-dlp |
| curl (external, not bundled) | curl (MIT/X derivate) | https://curl.se/ |
| FFmpeg / ffprobe (external, not bundled) | Depends on the installed build | https://ffmpeg.org/ |

## iPadOS (Swift) アプリ

SwiftUI、AVFoundation、WebKit を使用します。YouTube のリンクを開く時に [YouTube IFrame Player API](https://developers.google.com/youtube/iframe_api_reference) を読み込みます。プレーヤー本体は同梱しません。アプリアイコンは本リポジトリの Android 版 `ic_music.xml` を使っています。

## Android (Java) アプリ

| Dependency | License | Source |
|---|---|---|
| NewPipeExtractor v0.26.5 | GPL-3.0-or-later | https://github.com/TeamNewPipe/NewPipeExtractor/tree/v0.26.5 |
| AndroidX Media3 1.6.1 | Apache-2.0 | https://github.com/androidx/media/tree/1.6.1 |
| OkHttp 4.12.0 | Apache-2.0 | https://github.com/square/okhttp/tree/parent-4.12.0 |
| Gradle Wrapper | Apache-2.0 | https://github.com/gradle/gradle/tree/v8.11.1 |

NewPipeExtractor and Media3 pull transitive dependencies through Gradle.
Before public redistribution of a binary, include all applicable notices and corresponding source obligations.
Source code for Eco Music is provided with this deliverable. This build has no telemetry, advertising SDK or Google login.
