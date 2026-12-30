//! 音楽リンク（YouTube / YouTube Music / Spotify / Apple Music / SoundCloud / Bandcamp 等）
//! およびローカルファイル・フォルダの分類・正規化・検証。

use std::fmt;
use std::path::{Path, PathBuf};

const YT_HOSTS: [&str; 5] = [
	"music.youtube.com",
	"www.youtube.com",
	"youtube.com",
	"m.youtube.com",
	"youtu.be",
];

const HOSTS: [&str; 4] = [
	"music.youtube.com",
	"www.youtube.com",
	"youtube.com",
	"m.youtube.com",
];

/// 対応するローカル音声ファイル拡張子（小文字）。
pub const AUDIO_EXTENSIONS: [&str; 17] = [
	"mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma", "webm", "mkv", "mka", "aiff", "aif",
	"alac", "ape", "wv", "mpc",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotifyKind {
	Track,
	Album,
	Playlist,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKind {
	YouTubePlaylist(String),
	YouTubeTrack([u8; 11]),
	Spotify {
		kind: SpotifyKind,
		id: String,
		canonical: String,
	},
	AppleMusic {
		is_single: bool,
		song_id: Option<String>,
		canonical: String,
	},
	RemoteAudio {
		canonical: String,
		likely_single: bool,
	},
	LocalPath(PathBuf),
}

impl InputKind {
	pub fn canonical(&self) -> String {
		match self {
			Self::YouTubePlaylist(u) => u.clone(),
			Self::YouTubeTrack(id) => {
				let s = std::str::from_utf8(id).unwrap_or("");
				format!("https://www.youtube.com/watch?v={s}")
			}
			Self::Spotify { canonical, .. } => canonical.clone(),
			Self::AppleMusic { canonical, .. } => canonical.clone(),
			Self::RemoteAudio { canonical, .. } => canonical.clone(),
			Self::LocalPath(p) => p.to_string_lossy().into_owned(),
		}
	}

	pub fn is_single_track(&self) -> bool {
		match self {
			Self::YouTubeTrack(_) => true,
			Self::Spotify { kind, .. } => *kind == SpotifyKind::Track,
			Self::AppleMusic { is_single, .. } => *is_single,
			Self::RemoteAudio { likely_single, .. } => *likely_single,
			Self::LocalPath(p) => p.is_file(),
			Self::YouTubePlaylist(_) => false,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlError(pub String);

impl fmt::Display for UrlError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for UrlError {}

fn err_untrusted() -> UrlError {
	UrlError(
		"https:// URL（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）またはローカルパスを入力してください"
			.into(),
	)
}

fn err_no_id() -> UrlError {
	UrlError("再生リストID（list=…）がありません".into())
}

fn err_radio() -> UrlError {
	UrlError("自動生成ラジオではなく、固定の再生リストを指定してください".into())
}

/// `%XX` 形式のパーセントエンコードのみをデコードする（不正なUTF-8は置換文字になる）。
fn percent_decode(value: &str) -> String {
	let bytes = value.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%' && i + 2 < bytes.len() {
			let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
			match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
				(Some(h), Some(l)) => {
					out.push(h * 16 + l);
					i += 3;
				}
				_ => {
					out.push(bytes[i]);
					i += 1;
				}
			}
		} else {
			out.push(bytes[i]);
			i += 1;
		}
	}
	String::from_utf8_lossy(&out).into_owned()
}

fn is_playlist_id(id: &str) -> bool {
	(2..=200).contains(&id.chars().count())
		&& id
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 11文字のYouTube動画IDか検証する。
pub fn is_track_id(id: &str) -> bool {
	id.len() == 11
		&& id
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 11文字のYouTube動画IDを固定長バイト配列へ変換する。
pub fn parse_track_id(id: &str) -> Option<[u8; 11]> {
	if !is_track_id(id) {
		return None;
	}
	let mut buf = [0u8; 11];
	buf.copy_from_slice(id.as_bytes());
	Some(buf)
}

/// 動画URLから11文字のYouTube動画IDを取り出す（mpvの`path`プロパティ解析用）。
pub fn video_id_from_url(value: &str) -> Option<[u8; 11]> {
	let parsed = url::Url::parse(value.trim()).ok()?;
	if parsed.scheme() != "https" || !parsed.host_str().is_some_and(|h| HOSTS.contains(&h)) {
		return None;
	}
	for pair in parsed.query().unwrap_or_default().split('&') {
		let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
		if percent_decode(key) == "v" {
			let decoded = percent_decode(val);
			return parse_track_id(&decoded);
		}
	}
	None
}

/// 動画IDからYouTubeの軽量サムネイルURL（320x180 JPEG）を組み立てる。
pub fn thumbnail_url(id: &str) -> Option<String> {
	if !is_track_id(id) {
		return None;
	}
	Some(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
}

fn is_disallowed_auto_list(id: &str) -> bool {
	if id.starts_with("RDCLAK5uy_") {
		return false; // YouTube Music 公式キュレーション公開再生リスト
	}
	id.starts_with("RD") || id.starts_with("UL")
}

/// ループバック・プライベート・リンクローカル等の内部 IP アドレスへの SSRF 接続を遮断する。
fn is_disallowed_host(host: &str) -> bool {
	let h = host.trim_start_matches('[').trim_end_matches(']');
	if h == "localhost" || h.ends_with(".local") || h.ends_with(".localhost") {
		return true;
	}
	if let Ok(ip) = h.parse::<std::net::IpAddr>() {
		return match ip {
			std::net::IpAddr::V4(v4) => {
				v4.is_loopback()
					|| v4.is_private()
					|| v4.is_link_local()
					|| v4.is_unspecified()
					|| v4.is_broadcast()
					|| v4.is_multicast()
					|| (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64) // CGNAT 100.64.0.0/10
			}
			std::net::IpAddr::V6(v6) => {
				v6.is_loopback()
					|| v6.is_unspecified()
					|| v6.is_multicast()
					|| ((v6.segments()[0] & 0xfe00) == 0xfc00) // ULA fc00::/7
					|| ((v6.segments()[0] & 0xffc0) == 0xfe80) // link-local fe80::/10
			}
		};
	}
	!h.contains('.')
}

/// 入力を検証し、正規形 `https://www.youtube.com/playlist?list=<ID>` を返す。
pub fn playlist_url(value: &str) -> Result<String, UrlError> {
	let trimmed = value.trim();
	let parsed = url::Url::parse(trimmed).map_err(|_| err_untrusted())?;
	if parsed.scheme() != "https"
		|| !parsed.host_str().is_some_and(|h| HOSTS.contains(&h))
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.port().is_some_and(|p| p != 443)
	{
		return Err(err_untrusted());
	}
	let mut ids = Vec::new();
	for pair in parsed.query().unwrap_or_default().split('&') {
		let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
		if percent_decode(key) == "list" {
			ids.push(percent_decode(val));
		}
	}
	if ids.len() != 1 {
		return Err(err_no_id());
	}
	let id = &ids[0];
	if !is_playlist_id(id) {
		return Err(err_no_id());
	}
	if is_disallowed_auto_list(id) {
		return Err(err_radio());
	}
	Ok(format!("https://www.youtube.com/playlist?list={id}"))
}

/// パスが対応ローカル音声ファイルか判定する。
pub fn is_audio_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// `~` 展開および `file://` URI 解決を行ってローカルパスへ変換する。
pub fn parse_local_path(raw: &str) -> Option<PathBuf> {
	let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
	if trimmed.is_empty() {
		return None;
	}
	let path = if trimmed.starts_with("file://") {
		let uri = url::Url::parse(trimmed).ok()?;
		if uri.host_str().is_some() {
			return None;
		}
		uri.to_file_path().ok()?
	} else if let Ok(rest) = Path::new(trimmed).strip_prefix("~") {
		std::env::home_dir()?.join(rest)
	} else {
		let p = Path::new(trimmed);
		if !p.is_absolute() && !p.starts_with(".") && !p.starts_with("..") {
			return None;
		}
		p.to_owned()
	};
	// Windows: 貼り付けられた UNC やデバイスパスで共有先に接続しない。
	#[cfg(windows)]
	if let Some(std::path::Component::Prefix(prefix)) = path.components().next()
		&& !matches!(
			prefix.kind(),
			std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
		) {
		return None;
	}
	path.exists().then_some(path)
}

/// 任意の音楽リンク（単曲・再生リスト・アルバム）またはローカルファイル/フォルダを分類・正規化する。
pub fn classify_input(raw: &str) -> Result<InputKind, UrlError> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return Err(err_untrusted());
	}
	// ローカルファイル・フォルダの判定を先に行う
	if let Some(local) = parse_local_path(trimmed) {
		if local.is_dir() || (local.is_file() && is_audio_file(&local)) {
			return Ok(InputKind::LocalPath(local));
		}
		return Err(UrlError(
			"対応していないローカルファイル形式です（mp3/flac/ogg/opus/m4a/wav/webm等）".into(),
		));
	}

	let parsed = url::Url::parse(trimmed).map_err(|_| err_untrusted())?;
	if parsed.scheme() != "https"
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.port().is_some_and(|p| p != 443)
	{
		return Err(err_untrusted());
	}
	let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
		return Err(err_untrusted());
	};
	if is_disallowed_host(&host) {
		return Err(err_untrusted());
	}

	// 1. YouTube / YouTube Music
	if YT_HOSTS.contains(&host.as_str()) {
		let mut list_ids = Vec::new();
		let mut vid_id = None;
		for pair in parsed.query().unwrap_or_default().split('&') {
			let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
			let key = percent_decode(k);
			if key == "list" {
				let val = percent_decode(v);
				if !val.is_empty() {
					list_ids.push(val);
				}
			} else if key == "v" {
				vid_id = parse_track_id(&percent_decode(v));
			}
		}
		// youtu.be/<id> または /shorts/<id> または /live/<id>
		if vid_id.is_none() {
			let segs: Vec<&str> = parsed
				.path_segments()
				.map(|s| s.filter(|p| !p.is_empty()).collect())
				.unwrap_or_default();
			if host == "youtu.be" && !segs.is_empty() {
				vid_id = parse_track_id(segs[0]);
			} else if segs.len() >= 2 && matches!(segs[0], "shorts" | "live" | "embed") {
				vid_id = parse_track_id(segs[1]);
			}
		}
		// 明示的な再生リストURL（/playlist?list=...）または固定リストID付きURL
		let path_is_playlist = parsed.path().starts_with("/playlist");
		if list_ids.len() == 1 {
			let id = &list_ids[0];
			if is_playlist_id(id) && !is_disallowed_auto_list(id) {
				if path_is_playlist || vid_id.is_none() {
					return Ok(InputKind::YouTubePlaylist(format!(
						"https://www.youtube.com/playlist?list={id}"
					)));
				}
				// watch?v=...&list=PL... は従来どおり再生リストとして扱う
				return Ok(InputKind::YouTubePlaylist(format!(
					"https://www.youtube.com/playlist?list={id}"
				)));
			} else if path_is_playlist {
				return Err(err_radio());
			}
		}
		if let Some(id) = vid_id {
			return Ok(InputKind::YouTubeTrack(id));
		}
		return Err(err_no_id());
	}

	// 2. Spotify (open.spotify.com/[intl-xx/]{track|album|playlist}/<id>)
	if host == "open.spotify.com" || host == "play.spotify.com" {
		let segs: Vec<&str> = parsed
			.path_segments()
			.map(|s| s.filter(|p| !p.is_empty()).collect())
			.unwrap_or_default();
		let mut i = 0;
		if segs.first().is_some_and(|s| s.starts_with("intl-")) {
			i += 1;
		}
		if segs.get(i).copied() == Some("embed") {
			i += 1;
		}
		if let (Some(&kind_str), Some(&id)) = (segs.get(i), segs.get(i + 1))
			&& id.len() >= 10
			&& id.chars().all(|c| c.is_ascii_alphanumeric())
		{
			let kind = match kind_str {
				"track" => Some(SpotifyKind::Track),
				"album" => Some(SpotifyKind::Album),
				"playlist" => Some(SpotifyKind::Playlist),
				_ => None,
			};
			if let Some(kind) = kind {
				let k = match kind {
					SpotifyKind::Track => "track",
					SpotifyKind::Album => "album",
					SpotifyKind::Playlist => "playlist",
				};
				return Ok(InputKind::Spotify {
					kind,
					id: id.to_owned(),
					canonical: format!("https://open.spotify.com/{k}/{id}"),
				});
			}
		}
		return Err(err_untrusted());
	}

	// 3. Apple Music (music.apple.com)
	if host == "music.apple.com" || host == "geo.music.apple.com" {
		let segs: Vec<&str> = parsed
			.path_segments()
			.map(|s| s.filter(|p| !p.is_empty()).collect())
			.unwrap_or_default();
		let song_param = parsed
			.query()
			.unwrap_or_default()
			.split('&')
			.find_map(|p| {
				let (k, v) = p.split_once('=')?;
				(k == "i" && !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
					.then(|| v.to_owned())
			});
		let is_song_path = segs.contains(&"song");
		let is_album_or_pl = segs.iter().any(|&s| s == "album" || s == "playlist");
		if is_song_path || is_album_or_pl {
			let is_single = is_song_path || song_param.is_some();
			return Ok(InputKind::AppleMusic {
				is_single,
				song_id: song_param,
				canonical: parsed.as_str().to_owned(),
			});
		}
		return Err(err_untrusted());
	}

	// 4. SoundCloud / Bandcamp / その他 yt-dlp 対応 HTTPS 音楽サイト全般
	let path = parsed.path().to_ascii_lowercase();
	let likely_single = if host == "soundcloud.com" || host.ends_with(".soundcloud.com") {
		!path.contains("/sets/") && !path.ends_with("/tracks") && !path.ends_with("/likes")
	} else if host.ends_with(".bandcamp.com") || host == "bandcamp.com" {
		path.contains("/track/")
	} else {
		!path.contains("playlist") && !path.contains("/album") && !path.contains("/sets/")
	};
	Ok(InputKind::RemoteAudio {
		canonical: parsed.as_str().to_owned(),
		likely_single,
	})
}

/// ブックマーク保存用に任意の有効入力（マルチサイトURL・ローカルパス・論理演算式）を正規化する。
pub fn normalize_bookmark_url(raw: &str) -> Result<String, UrlError> {
	crate::expr::parse_expr(raw).map(|e| e.canonical())
}

/// 任意の HTTPS サムネイル URL として安全か検証する。
pub fn is_safe_https_url(raw: &str) -> bool {
	let Ok(parsed) = url::Url::parse(raw.trim()) else {
		return false;
	};
	parsed.scheme() == "https"
		&& parsed.username().is_empty()
		&& parsed.password().is_none()
		&& parsed
			.host_str()
			.is_some_and(|h| !is_disallowed_host(&h.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn local_paths_and_file_urls_preserve_unicode_and_reserved_characters() {
		let dir = std::env::temp_dir().join(format!("eco-{}", rand::random::<u64>()));
		std::fs::create_dir(&dir).unwrap();
		let path = dir.join("音楽 + #100%.WAV");
		std::fs::write(&path, []).unwrap();
		let uri = url::Url::from_file_path(&path).unwrap();
		for input in [
			path.display().to_string(),
			format!("\"{}\"", path.display()),
			uri.to_string(),
		] {
			assert_eq!(
				classify_input(&input),
				Ok(InputKind::LocalPath(path.clone()))
			);
		}
		assert!(parse_local_path("file://example.org/share/test.wav").is_none());
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn canonical_url() {
		assert_eq!(
			playlist_url("https://music.youtube.com/watch?v=123&list=PLabc-12_3").unwrap(),
			"https://www.youtube.com/playlist?list=PLabc-12_3"
		);
		assert_eq!(
			playlist_url("  https://m.youtube.com/playlist?list=PLx  ").unwrap(),
			"https://www.youtube.com/playlist?list=PLx"
		);
		// 明示的な443ポートとパーセントエンコードされたIDは許可する
		assert_eq!(
			playlist_url("https://www.youtube.com:443/playlist?list=PLa%2Db").unwrap(),
			"https://www.youtube.com/playlist?list=PLa-b"
		);
	}

	#[test]
	fn reject_untrusted_inputs() {
		for url in [
			"http://youtube.com/playlist?list=PL12",
			"https://youtube.com.evil.test/?list=PL12",
			"https://evil@youtube.com/?list=PL12",
			"https://youtube.com:8443/?list=PL12",
			"file:///tmp/foo",
			"--exec=oops",
			"https://youtube.com/?list=PL1&list=PL2",
			"https://youtube.com/?list=RD123",
			"https://youtube.com/?list=ULxyz",
			"https://youtube.com/?list=A",
			"https://youtube.com/?list=",
			"https://youtube.com/",
			"",
		] {
			assert!(playlist_url(url).is_err(), "should reject: {url}");
		}
	}

	#[test]
	fn extract_video_id_and_thumbnail_url() {
		let id = video_id_from_url("https://www.youtube.com/watch?v=abcdefghijk").unwrap();
		assert_eq!(&id, b"abcdefghijk");
		assert_eq!(
			thumbnail_url("abcdefghijk").as_deref(),
			Some("https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg")
		);
		assert!(video_id_from_url("https://evil.example/watch?v=abcdefghijk").is_none());
		assert!(video_id_from_url("https://www.youtube.com/watch?v=short").is_none());
		assert!(thumbnail_url("../etc/pass").is_none());
	}

	#[test]
	fn classifies_multi_site_single_and_playlist_inputs() {
		assert_eq!(
			classify_input("https://youtu.be/6Ks9W4VGmbw").unwrap(),
			InputKind::YouTubeTrack(*b"6Ks9W4VGmbw")
		);
		assert_eq!(
			classify_input("https://music.youtube.com/watch?v=6Ks9W4VGmbw").unwrap(),
			InputKind::YouTubeTrack(*b"6Ks9W4VGmbw")
		);
		assert_eq!(
			classify_input("https://open.spotify.com/intl-ja/track/4cOdK2wGLETKBW3PvgPWqT?si=abc")
				.unwrap(),
			InputKind::Spotify {
				kind: SpotifyKind::Track,
				id: "4cOdK2wGLETKBW3PvgPWqT".into(),
				canonical: "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into(),
			}
		);
		assert!(
			!classify_input("https://open.spotify.com/album/4LH4d3cOWNNsVw41Gqt2kv")
				.unwrap()
				.is_single_track()
		);
		assert!(
			classify_input("https://music.apple.com/us/album/dark-side/1065973699?i=1065973702")
				.unwrap()
				.is_single_track()
		);
		assert!(
			!classify_input("https://music.apple.com/us/album/dark-side/1065973699")
				.unwrap()
				.is_single_track()
		);
		assert!(
			classify_input("https://soundcloud.com/artist/my-song")
				.unwrap()
				.is_single_track()
		);
		assert!(
			!classify_input("https://soundcloud.com/artist/sets/my-playlist")
				.unwrap()
				.is_single_track()
		);
		assert!(
			classify_input("https://artist.bandcamp.com/track/cool-track")
				.unwrap()
				.is_single_track()
		);
		assert!(
			!classify_input("https://artist.bandcamp.com/album/cool-album")
				.unwrap()
				.is_single_track()
		);
		assert!(classify_input("http://soundcloud.com/artist/song").is_err());
	}

	#[test]
	fn rejects_private_loopback_ssrf_ips_and_allows_curated_yt_music_playlists() {
		// BUG-E4: private/loopback/link-local IPv4 addresses must be rejected
		for ssrf in [
			"https://127.0.0.1/secret",
			"https://169.254.169.254/latest/meta-data/",
			"https://10.0.0.1/internal",
			"https://172.16.0.5/internal",
			"https://192.168.1.1/admin",
			"https://0.0.0.0/local",
		] {
			assert!(classify_input(ssrf).is_err(), "must reject SSRF host: {ssrf}");
			assert!(!is_safe_https_url(ssrf), "thumbnail URL must reject SSRF host: {ssrf}");
		}

		// BUG-E5: Desktop parity with Android for curated YouTube Music RDCLAK5uy_ playlists
		let curated =
			"https://music.youtube.com/playlist?list=RDCLAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY";
		assert_eq!(
			playlist_url(curated).unwrap(),
			"https://www.youtube.com/playlist?list=RDCLAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY"
		);
		assert_eq!(
			classify_input(curated).unwrap(),
			InputKind::YouTubePlaylist(
				"https://www.youtube.com/playlist?list=RDCLAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY"
					.into()
			)
		);
	}
}
