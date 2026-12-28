//! Eco Music / Desktop: UI非依存の中核部品（インプロセスWebM/Opus再生・yt-dlp抽出・ブックマーク・
//! フォールバックmpv IPC・サムネイル取得）。認証情報や音声・画像データは永続化しない。

pub mod audio;
pub mod bookmarks;
pub mod expr;
pub mod extract;
pub mod i18n;
#[cfg(unix)]
pub mod player;
mod process;
#[cfg_attr(any(target_os = "macos", windows), path = "search_desktop.rs")]
pub mod search;
pub mod settings;
pub mod shuffle;
mod storage;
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
	#[cfg(unix)]
	Ready,
	Mpv(Value),
	PlayerError(String),
	Loaded {
		token: u64,
		url: String,
		title: String,
		tracks: Vec<extract::Track>,
		is_single_track: bool,
		next_cursor: Option<extract::PageCursor>,
		total_hint: Option<usize>,
	},
	LoadedMore {
		token: u64,
		tracks: Vec<extract::Track>,
		next_cursor: Option<extract::PageCursor>,
		total_hint: Option<usize>,
	},
	LoadMoreError {
		token: u64,
		code: String,
	},
	LoadError(String),
	Thumbnail {
		token: u64,
		key: String,
		image: thumbnail::DecodedImage,
	},
	PickedLocalPath(String),
}
