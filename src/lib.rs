//! Eco Music / Linux: UI非依存の中核部品（インプロセスWebM/Opus再生・yt-dlp抽出・ブックマーク・
//! フォールバックmpv IPC・サムネイル取得）。認証情報や音声・画像データは永続化しない。

pub mod audio;
pub mod bookmarks;
pub mod extract;
pub mod player;
pub mod shuffle;
pub mod thumbnail;
pub mod urls;

use serde_json::Value;

/// Linux(glibc)で解放済みヒープページをOSへ返却する。
#[inline]
pub fn trim_heap() {
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	unsafe {
		unsafe extern "C" {
			fn malloc_trim(pad: libc::size_t) -> libc::c_int;
		}
		malloc_trim(0);
	}
}

/// バックグラウンドスレッドからUIへ渡すイベント。
#[derive(Debug)]
pub enum EcoEvent {
	Ready,
	Mpv(Value),
	PlayerError(String),
	Loaded {
		token: u64,
		url: String,
		title: String,
		tracks: Vec<extract::Track>,
	},
	LoadError(String),
	Thumbnail {
		token: u64,
		id: [u8; 11],
		image: thumbnail::DecodedImage,
	},
}
