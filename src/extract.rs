//! マルチサイト（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）および
//! ローカルファイル・フォルダからの曲一覧・単曲抽出。
//! 省メモリ化: `--lazy-playlist` + 1行ずつのストリーミング解析により、巨大リストでも
//! パース時のピークメモリをO(1)に抑える。

use crate::urls::{self, InputKind, SpotifyKind};
use serde::Deserialize;
use serde::de::{self, Deserializer, Visitor};
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 無制限に取得するためのタイムアウト。旧実装の150秒は2000曲基準だった。
pub const EXTRACT_TIMEOUT: Duration = Duration::from_secs(600);
/// 1 回のページロードで取得する件数（初期ロード・スクロール追加ロード共通）。
pub const PAGE_SIZE: usize = 100;
pub const YT_DLP: &str = "yt-dlp";

#[derive(Debug)]
pub enum ExtractError {
	/// yt-dlpバイナリが存在しない
	NotFound,
	/// キャンセルされた
	Cancelled,
	/// タイムアウト
	Timeout,
	/// URLが不正
	Invalid(urls::UrlError),
	/// 取得に失敗した（終了コード・通信・内容のいずれか）
	Failed(&'static str),
}

impl fmt::Display for ExtractError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			ExtractError::NotFound => {
				f.write_str("yt-dlp がありません。READMEの依存パッケージを導入してください")
			}
			ExtractError::Cancelled => f.write_str("取得を中止しました"),
			ExtractError::Timeout => f.write_str("取得がタイムアウトしました"),
			ExtractError::Invalid(e) => f.write_str(&e.0),
			ExtractError::Failed(msg) => f.write_str(msg),
		}
	}
}

impl std::error::Error for ExtractError {}

/// 音源の種別（YouTube固定長ID / 汎用HTTPS URL / 構造化検索クエリ / ローカルファイル）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackSource {
	YouTube([u8; 11]),
	RemoteUrl(Box<str>),
	SearchQuery {
		artist: Box<str>,
		title: Box<str>,
		expected_duration_secs: Option<u32>,
	},
	LocalFile(Box<Path>),
}

/// 省メモリな曲情報。YouTube 動画は 11 バイト固定長で保持し、他サイト・ローカルファイルも統一管理する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
	pub title: Box<str>,
	pub source: TrackSource,
	pub thumbnail: Option<Box<str>>,
}

/// 追加 100 件ロード用のページカーソル。
#[derive(Debug, Clone)]
pub enum PageCursor {
	YouTubePlaylist {
		url: String,
		next_start: usize,
	},
	RemoteYtdlp {
		url: String,
		next_start: usize,
	},
	SpotifyPlaylist {
		id: String,
		token: String,
		next_offset: usize,
		total_count: Option<usize>,
	},
	Buffered {
		remaining: Vec<Track>,
	},
}

#[derive(Debug, Clone)]
pub struct LoadedSource {
	pub title: String,
	pub canonical_url: String,
	pub tracks: Vec<Track>,
	pub is_single_track: bool,
	pub next_cursor: Option<PageCursor>,
	pub total_hint: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct LoadedPage {
	pub tracks: Vec<Track>,
	pub next_cursor: Option<PageCursor>,
	pub total_hint: Option<usize>,
}

impl Track {
	pub fn new(id: &str, title: impl Into<Box<str>>) -> Option<Self> {
		let id = urls::parse_track_id(id)?;
		Some(Self {
			title: title.into(),
			source: TrackSource::YouTube(id),
			thumbnail: None,
		})
	}

	pub fn from_youtube_id(id: [u8; 11], title: impl Into<Box<str>>) -> Self {
		Self {
			title: title.into(),
			source: TrackSource::YouTube(id),
			thumbnail: None,
		}
	}

	pub fn from_remote_url(
		url: impl Into<Box<str>>,
		title: impl Into<Box<str>>,
		thumbnail: Option<Box<str>>,
	) -> Self {
		Self {
			title: title.into(),
			source: TrackSource::RemoteUrl(url.into()),
			thumbnail,
		}
	}

	pub fn from_search_query(
		artist: impl Into<Box<str>>,
		track_title: impl Into<Box<str>>,
		display_title: impl Into<Box<str>>,
		expected_duration_secs: Option<u32>,
		thumbnail: Option<Box<str>>,
	) -> Self {
		Self {
			title: display_title.into(),
			source: TrackSource::SearchQuery {
				artist: artist.into(),
				title: track_title.into(),
				expected_duration_secs,
			},
			thumbnail,
		}
	}

	pub fn from_local_file(
		path: PathBuf,
		title: impl Into<Box<str>>,
		thumbnail: Option<Box<str>>,
	) -> Self {
		Self {
			title: title.into(),
			source: TrackSource::LocalFile(path.into_boxed_path()),
			thumbnail,
		}
	}

	/// 曲を一意に識別するキー（プリロード・サムネイル一致判定用）。
	pub fn key(&self) -> String {
		match &self.source {
			TrackSource::YouTube(id) => format!("yt:{}", std::str::from_utf8(id).unwrap_or("")),
			TrackSource::RemoteUrl(u) => format!("url:{u}"),
			TrackSource::SearchQuery { artist, title, .. } => format!("q:{artist}::{title}"),
			TrackSource::LocalFile(p) => format!("file:{}", p.to_string_lossy()),
		}
	}

	/// YouTube 動画ID（該当する場合のみ）。
	#[inline]
	pub fn id_str(&self) -> &str {
		match &self.source {
			TrackSource::YouTube(id) => std::str::from_utf8(id).unwrap_or(""),
			_ => "",
		}
	}

	/// 再生URL・パス文字列を組み立てる。
	pub fn url(&self) -> String {
		match &self.source {
			TrackSource::YouTube(id) => {
				format!(
					"https://www.youtube.com/watch?v={}",
					std::str::from_utf8(id).unwrap_or("")
				)
			}
			TrackSource::RemoteUrl(u) => u.as_ref().to_owned(),
			TrackSource::SearchQuery { artist, title, .. } => {
				if artist.is_empty() {
					format!("ytdl://ytsearch1:{title}")
				} else {
					format!("ytdl://ytsearch1:{artist} - {title}")
				}
			}
			TrackSource::LocalFile(p) => p.to_string_lossy().into_owned(),
		}
	}

	/// m3u へ1行書き出す（mpv フォールバック用）。
	pub fn write_url_line(&self, w: &mut impl Write) -> std::io::Result<()> {
		match &self.source {
			TrackSource::YouTube(id) => {
				w.write_all(b"https://www.youtube.com/watch?v=")?;
				w.write_all(id)?;
				w.write_all(b"\n")
			}
			_ => {
				w.write_all(self.url().as_bytes())?;
				w.write_all(b"\n")
			}
		}
	}

	/// サムネイル URL またはローカル画像パスを返す。
	pub fn thumbnail_url(&self) -> Option<String> {
		if let Some(t) = &self.thumbnail {
			return Some(t.as_ref().to_owned());
		}
		match &self.source {
			TrackSource::YouTube(id) => Some(format!(
				"https://i.ytimg.com/vi/{}/mqdefault.jpg",
				std::str::from_utf8(id).unwrap_or("")
			)),
			_ => None,
		}
	}
}

/// 削除済み・非公開など再生不能な動画タイトルかを判定する。
pub fn is_unavailable_title(title: &str) -> bool {
	let trimmed = title.trim();
	if trimmed.is_empty() {
		return false;
	}
	let stripped = trimmed
		.strip_prefix('[')
		.and_then(|s| s.strip_suffix(']'))
		.unwrap_or(trimmed)
		.trim();
	matches!(
		stripped.to_ascii_lowercase().as_str(),
		"deleted video" | "private video" | "unavailable video"
	) || matches!(stripped, "削除された動画" | "非公開動画" | "利用できない動画")
}

/// 再生不能な公開設定かを判定する。
fn is_unavailable_status(availability: Option<&str>) -> bool {
	matches!(
		availability,
		Some("private" | "needs_auth" | "subscriber_only" | "premium_only")
	)
}

/// 文字列以外の JSON 値（null, 数値, 配列等）を無視して `None` にするデシリアライザ。
fn deserialize_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
	D: Deserializer<'de>,
{
	struct OptStrVisitor;

	impl<'de> Visitor<'de> for OptStrVisitor {
		type Value = Option<String>;

		fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			f.write_str("an optional string or ignored value")
		}

		fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
			Ok(Some(v.to_owned()))
		}

		fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
			Ok(Some(v))
		}

		fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(None)
		}

		fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
			while seq.next_element::<de::IgnoredAny>()?.is_some() {}
			Ok(None)
		}

		fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
			while map
				.next_entry::<de::IgnoredAny, de::IgnoredAny>()?
				.is_some()
			{}
			Ok(None)
		}
	}

	deserializer.deserialize_any(OptStrVisitor)
}

#[derive(Deserialize)]
struct RawEntry {
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	id: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	title: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	availability: Option<String>,
}

#[derive(Deserialize)]
struct RawPlaylist {
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	title: Option<String>,
	#[serde(default)]
	entries: Vec<Option<RawEntry>>,
}

#[derive(Deserialize)]
struct CompactLine {
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	p: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	i: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	u: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	t: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	a: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	th: Option<String>,
}

/// 任意の音楽リンク（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）、
/// ローカルファイル・フォルダ、または集合論理演算式 `(A) | (B)`, `(A) & (B)` 等から先頭 `PAGE_SIZE`（100）件を読み込む。
pub fn load_source(value: &str, cancel: &AtomicBool) -> Result<LoadedSource, ExtractError> {
	let expr = crate::expr::parse_expr(value).map_err(ExtractError::Invalid)?;
	if !expr.is_compound()
		&& let crate::expr::SetExpr::Atom { kind, .. } = expr
	{
		return load_single_kind(kind, cancel);
	}
	let canonical_url = expr.canonical();
	let (title, all_tracks) = eval_set_expr(&expr, cancel)?;
	let (tracks, next_cursor, total_hint) = split_initial_page(all_tracks);
	Ok(LoadedSource {
		title,
		canonical_url,
		tracks,
		is_single_track: false,
		next_cursor,
		total_hint,
	})
}

fn load_single_kind(kind: InputKind, cancel: &AtomicBool) -> Result<LoadedSource, ExtractError> {
	let canonical_url = kind.canonical();
	match kind {
		InputKind::LocalPath(path) => load_local_path(&path, canonical_url),
		InputKind::YouTubeTrack(id) => {
			let id_s = std::str::from_utf8(&id).unwrap_or("YouTube");
			let track = Track::from_youtube_id(id, id_s);
			Ok(LoadedSource {
				title: id_s.to_owned(),
				canonical_url,
				tracks: vec![track],
				is_single_track: true,
				next_cursor: None,
				total_hint: Some(1),
			})
		}
		InputKind::YouTubePlaylist(url) => load_youtube_playlist_first_page(&url, cancel),
		InputKind::Spotify { kind, id, .. } => load_spotify(kind, &id, canonical_url, cancel),
		InputKind::AppleMusic {
			is_single,
			song_id,
			..
		} => load_apple_music(&canonical_url, is_single, song_id.as_deref(), cancel),
		InputKind::RemoteAudio {
			likely_single, ..
		} => load_remote_ytdlp_first_page(&canonical_url, likely_single, cancel),
	}
}

/// 集合演算の各オペランド向けに全ページの曲一覧を読み込む。
fn load_all_tracks_for_kind(
	kind: InputKind,
	cancel: &AtomicBool,
) -> Result<(String, Vec<Track>), ExtractError> {
	let loaded = load_single_kind(kind, cancel)?;
	let title = loaded.title;
	let mut all = loaded.tracks;
	let mut cursor = loaded.next_cursor;
	while let Some(c) = cursor {
		if cancel.load(Ordering::Relaxed) {
			return Err(ExtractError::Cancelled);
		}
		let page = load_next_page(c, cancel)?;
		all.extend(page.tracks);
		cursor = page.next_cursor;
	}
	Ok((title, all))
}

fn eval_set_expr(
	expr: &crate::expr::SetExpr,
	cancel: &AtomicBool,
) -> Result<(String, Vec<Track>), ExtractError> {
	use crate::expr::{self, SetExpr};
	if cancel.load(Ordering::Relaxed) {
		return Err(ExtractError::Cancelled);
	}
	match expr {
		SetExpr::Atom { kind, .. } => load_all_tracks_for_kind(kind.clone(), cancel),
		SetExpr::Union(l, r)
		| SetExpr::Intersect(l, r)
		| SetExpr::Diff(l, r)
		| SetExpr::Xor(l, r) => {
			let (left_res, right_res) = std::thread::scope(|s| {
				let h_l = s.spawn(|| eval_set_expr(l, cancel));
				let h_r = s.spawn(|| eval_set_expr(r, cancel));
				(
					h_l.join().unwrap_or(Err(ExtractError::Failed("論理式の左側評価に失敗しました。"))),
					h_r.join().unwrap_or(Err(ExtractError::Failed("論理式の右側評価に失敗しました。"))),
				)
			});
			let (lt, lv) = left_res?;
			let (rt, rv) = right_res?;
			let (op_sym, tracks) = match expr {
				SetExpr::Union(_, _) => ("|", expr::eval_union(lv, rv)),
				SetExpr::Intersect(_, _) => ("&", expr::eval_intersect(lv, rv)),
				SetExpr::Diff(_, _) => ("-", expr::eval_diff(lv, rv)),
				SetExpr::Xor(_, _) => ("^", expr::eval_xor(lv, rv)),
				SetExpr::Atom { .. } => unreachable!(),
			};
			Ok((format!("({lt} {op_sym} {rt})"), tracks))
		}
	}
}

/// ページカーソルから次の `PAGE_SIZE`（100）件を追加読み込みする。
pub fn load_next_page(cursor: PageCursor, cancel: &AtomicBool) -> Result<LoadedPage, ExtractError> {
	match cursor {
		PageCursor::YouTubePlaylist { url, next_start } => {
			let end = next_start + PAGE_SIZE - 1;
			let range = format!("{next_start}-{end}");
			let mut cmd = Command::new(YT_DLP);
			cmd
				.args([
					"--ignore-config",
					"--flat-playlist",
					"--lazy-playlist",
					"--no-warnings",
					"--skip-download",
					"--ignore-errors",
					"--socket-timeout",
					"15",
					"--retries",
					"2",
					"--playlist-items",
					&range,
					"--print",
					r#"{"p":%(playlist_title|"")j,"i":%(id|"")j,"t":%(title|"")j,"a":%(availability|"")j}"#,
					"--",
				])
				.arg(&url);
			let (_, tracks, raw_count) =
				run_streaming_playlist_allow_empty(&mut cmd, cancel, EXTRACT_TIMEOUT)?;
			let next_cursor = (raw_count >= PAGE_SIZE).then(|| PageCursor::YouTubePlaylist {
				url,
				next_start: next_start + PAGE_SIZE,
			});
			Ok(LoadedPage {
				tracks,
				next_cursor,
				total_hint: None,
			})
		}
		PageCursor::RemoteYtdlp { url, next_start } => {
			let end = next_start + PAGE_SIZE - 1;
			let range = format!("{next_start}-{end}");
			let mut cmd = Command::new(YT_DLP);
			cmd
				.args([
					"--ignore-config",
					"--flat-playlist",
					"--lazy-playlist",
					"--no-warnings",
					"--skip-download",
					"--ignore-errors",
					"--socket-timeout",
					"15",
					"--retries",
					"2",
					"--playlist-items",
					&range,
					"--print",
					r#"{"p":%(playlist_title|"")j,"i":%(id|"")j,"u":%(webpage_url|%(url|""))j,"t":%(title|"")j,"a":%(availability|"")j,"th":%(thumbnail|"")j}"#,
					"--",
				])
				.arg(&url);
			let (_, tracks, raw_count) =
				run_streaming_playlist_allow_empty(&mut cmd, cancel, EXTRACT_TIMEOUT)?;
			let next_cursor = (raw_count >= PAGE_SIZE).then(|| PageCursor::RemoteYtdlp {
				url,
				next_start: next_start + PAGE_SIZE,
			});
			Ok(LoadedPage {
				tracks,
				next_cursor,
				total_hint: None,
			})
		}
		PageCursor::SpotifyPlaylist {
			id,
			mut token,
			next_offset,
			total_count,
		} => {
			let page_res = fetch_spotify_playlist_page(&id, &token, next_offset, PAGE_SIZE, cancel);
			let page = match page_res {
				Ok(v) => v,
				Err(ExtractError::Cancelled) => return Err(ExtractError::Cancelled),
				Err(_) => {
					// トークン期限切れ時は公開 Embed から匿名トークンを 1 度だけ再取得する
					let embed_url = format!("https://open.spotify.com/embed/playlist/{id}");
					let html = fetch_public_html(&embed_url, cancel)?;
					let next_json = extract_spotify_next_data(&html)?;
					let refreshed = next_json
						.pointer("/props/pageProps/state/settings/session/accessToken")
						.and_then(|v| v.as_str())
						.filter(|s| !s.is_empty())
						.ok_or(ExtractError::Failed("Spotify トークンを再取得できませんでした。"))?;
					token = refreshed.to_owned();
					fetch_spotify_playlist_page(&id, &token, next_offset, PAGE_SIZE, cancel)?
				}
			};
			let total = page.total_count.or(total_count);
			let advanced = next_offset + page.raw_len;
			let has_more = page.raw_len > 0 && total.is_none_or(|tc| advanced < tc);
			Ok(LoadedPage {
				tracks: page.tracks,
				next_cursor: has_more.then_some(PageCursor::SpotifyPlaylist {
					id,
					token,
					next_offset: advanced,
					total_count: total,
				}),
				total_hint: total,
			})
		}
		PageCursor::Buffered { mut remaining } => {
			let take_n = remaining.len().min(PAGE_SIZE);
			let tail = remaining.split_off(take_n);
			let next_cursor = (!tail.is_empty()).then_some(PageCursor::Buffered { remaining: tail });
			Ok(LoadedPage {
				tracks: remaining,
				next_cursor,
				total_hint: None,
			})
		}
	}
}

fn split_initial_page(mut all: Vec<Track>) -> (Vec<Track>, Option<PageCursor>, Option<usize>) {
	let total = all.len();
	if total <= PAGE_SIZE {
		return (all, None, Some(total));
	}
	let remaining = all.split_off(PAGE_SIZE);
	(
		all,
		Some(PageCursor::Buffered { remaining }),
		Some(total),
	)
}

fn load_youtube_playlist_first_page(
	url: &str,
	cancel: &AtomicBool,
) -> Result<LoadedSource, ExtractError> {
	let range = format!("1-{PAGE_SIZE}");
	let mut cmd = Command::new(YT_DLP);
	cmd
		.args([
			"--ignore-config",
			"--flat-playlist",
			"--lazy-playlist",
			"--no-warnings",
			"--skip-download",
			"--ignore-errors",
			"--socket-timeout",
			"15",
			"--retries",
			"2",
			"--playlist-items",
			&range,
			"--print",
			r#"{"p":%(playlist_title|"")j,"i":%(id|"")j,"t":%(title|"")j,"a":%(availability|"")j}"#,
			"--",
		])
		.arg(url);
	let (title, tracks, raw_count) = run_streaming_playlist_with_raw(&mut cmd, cancel, EXTRACT_TIMEOUT)?;
	let next_cursor = (raw_count >= PAGE_SIZE).then(|| PageCursor::YouTubePlaylist {
		url: url.to_owned(),
		next_start: PAGE_SIZE + 1,
	});
	Ok(LoadedSource {
		title,
		canonical_url: url.to_owned(),
		tracks,
		is_single_track: false,
		next_cursor,
		total_hint: None,
	})
}

/// ローカルの単一音声ファイルまたはフォルダ（再帰）を読み込む（100件ずつ遅延表示）。
pub fn load_local_path(path: &Path, canonical_url: String) -> Result<LoadedSource, ExtractError> {
	if path.is_file() {
		if !urls::is_audio_file(path) {
			return Err(ExtractError::Failed(
				"対応していないローカル音声ファイル形式です。",
			));
		}
		let title = file_stem_title(path);
		let thumb = path.parent().and_then(find_folder_cover);
		let track = Track::from_local_file(path.to_path_buf(), title.clone(), thumb);
		return Ok(LoadedSource {
			title,
			canonical_url,
			tracks: vec![track],
			is_single_track: true,
			next_cursor: None,
			total_hint: Some(1),
		});
	}
	if !path.is_dir() {
		return Err(ExtractError::Failed(
			"指定されたファイルまたはフォルダが見つかりません。",
		));
	}
	let mut files = Vec::new();
	collect_audio_files_recursive(path, &mut files);
	files.sort();
	if files.is_empty() {
		return Err(ExtractError::Failed(
			"フォルダ内に対応した音声ファイルが見つかりません。",
		));
	}
	let root_cover = find_folder_cover(path);
	let mut all_tracks = Vec::with_capacity(files.len());
	for f in files {
		let title = file_stem_title(&f);
		let thumb = f
			.parent()
			.and_then(find_folder_cover)
			.or_else(|| root_cover.clone());
		all_tracks.push(Track::from_local_file(f, title, thumb));
	}
	let dir_title = path
		.file_name()
		.and_then(|n| n.to_str())
		.filter(|s| !s.is_empty())
		.unwrap_or("Local Folder")
		.to_owned();
	let (tracks, next_cursor, total_hint) = split_initial_page(all_tracks);
	Ok(LoadedSource {
		title: dir_title,
		canonical_url,
		tracks,
		is_single_track: false,
		next_cursor,
		total_hint,
	})
}

fn file_stem_title(path: &Path) -> String {
	path.file_stem()
		.or_else(|| path.file_name())
		.and_then(|s| s.to_str())
		.filter(|s| !s.is_empty())
		.unwrap_or("Audio")
		.to_owned()
}

fn find_folder_cover(dir: &Path) -> Option<Box<str>> {
	const NAMES: [&str; 8] = [
		"cover.jpg",
		"cover.jpeg",
		"folder.jpg",
		"folder.jpeg",
		"album.jpg",
		"album.jpeg",
		"front.jpg",
		"front.jpeg",
	];
	for name in NAMES {
		let p = dir.join(name);
		if p.is_file() {
			return Some(p.to_string_lossy().into_owned().into_boxed_str());
		}
	}
	None
}

fn collect_audio_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
	let mut stack = vec![dir.to_path_buf()];
	while let Some(cur) = stack.pop() {
		let Ok(entries) = std::fs::read_dir(&cur) else {
			continue;
		};
		for entry in entries.flatten() {
			let p = entry.path();
			if p.is_dir() {
				stack.push(p);
			} else if p.is_file() && urls::is_audio_file(&p) {
				out.push(p);
			}
		}
	}
}

/// 汎用 HTTPS 音楽サイト（SoundCloud / Bandcamp / Niconico / Mixcloud / Vimeo 等）の先頭 100 件を取得する。
fn load_remote_ytdlp_first_page(
	url: &str,
	likely_single: bool,
	cancel: &AtomicBool,
) -> Result<LoadedSource, ExtractError> {
	let range = format!("1-{PAGE_SIZE}");
	let mut cmd = Command::new(YT_DLP);
	cmd
		.args([
			"--ignore-config",
			"--flat-playlist",
			"--lazy-playlist",
			"--no-warnings",
			"--skip-download",
			"--ignore-errors",
			"--socket-timeout",
			"15",
			"--retries",
			"2",
			"--playlist-items",
			&range,
			"--print",
			r#"{"p":%(playlist_title|"")j,"i":%(id|"")j,"u":%(webpage_url|%(url|""))j,"t":%(title|"")j,"a":%(availability|"")j,"th":%(thumbnail|"")j}"#,
			"--",
		])
		.arg(url);
	let (title, tracks, raw_count) = run_streaming_playlist_with_raw(&mut cmd, cancel, EXTRACT_TIMEOUT)?;
	let is_single_track = tracks.len() == 1 && likely_single && raw_count == 1;
	let final_title = if title == "Playlist" && tracks.len() == 1 {
		tracks[0].title.as_ref().to_owned()
	} else {
		title
	};
	let next_cursor = (!is_single_track && raw_count >= PAGE_SIZE).then(|| PageCursor::RemoteYtdlp {
		url: url.to_owned(),
		next_start: PAGE_SIZE + 1,
	});
	Ok(LoadedSource {
		title: final_title,
		canonical_url: url.to_owned(),
		tracks,
		is_single_track,
		next_cursor,
		total_hint: None,
	})
}

/// 単発 `curl` で公開 HTML ページ（Spotify Embed / Apple Music）を取得する（最大 4 MiB）。
fn fetch_public_html(url: &str, cancel: &AtomicBool) -> Result<String, ExtractError> {
	let mut cmd = Command::new("curl");
	cmd.args([
		"-sSL",
		"--fail",
		"--proto",
		"=https",
		"--max-redirs",
		"5",
		"--max-time",
		"15",
		"--max-filesize",
		"4194304",
		"-A",
		"Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
		"--",
		url,
	]);
	run_extractor(&mut cmd, cancel, Duration::from_secs(20))
}

const SPOTIFY_PATHFINDER_URL: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const SPOTIFY_FETCH_PLAYLIST_HASH: &str =
	"73a3b3470804983e4d55d83cd6cc99715019228fd999d51429cc69473a18789d";

/// Spotify 公開 Embed から匿名トークンを取得し、プレイリストは先頭 100 件を高速取得した上で
/// 続きの 100 件ずつをスクロール時にオンデマンド取得できる `PageCursor::SpotifyPlaylist` を返す。
fn load_spotify(
	kind: SpotifyKind,
	id: &str,
	canonical_url: String,
	cancel: &AtomicBool,
) -> Result<LoadedSource, ExtractError> {
	let k = match kind {
		SpotifyKind::Track => "track",
		SpotifyKind::Album => "album",
		SpotifyKind::Playlist => "playlist",
	};
	let embed_url = format!("https://open.spotify.com/embed/{k}/{id}");
	let html = fetch_public_html(&embed_url, cancel)?;
	let next_json = extract_spotify_next_data(&html)?;

	if kind == SpotifyKind::Playlist
		&& let Some(token) = next_json
			.pointer("/props/pageProps/state/settings/session/accessToken")
			.and_then(|v| v.as_str())
			.filter(|s| !s.is_empty())
		&& let Ok(page) = fetch_spotify_playlist_page(id, token, 0, PAGE_SIZE, cancel)
		&& !page.tracks.is_empty()
	{
		let has_more = page.raw_len > 0 && page.total_count.is_none_or(|tc| page.raw_len < tc);
		return Ok(LoadedSource {
			title: page.title.unwrap_or_else(|| "Spotify Playlist".to_owned()),
			canonical_url,
			tracks: page.tracks,
			is_single_track: false,
			next_cursor: has_more.then(|| PageCursor::SpotifyPlaylist {
				id: id.to_owned(),
				token: token.to_owned(),
				next_offset: page.raw_len,
				total_count: page.total_count,
			}),
			total_hint: page.total_count,
		});
	}

	parse_spotify_next_data(&next_json, kind == SpotifyKind::Track, canonical_url)
}

fn post_spotify_pathfinder(
	token: &str,
	body: &str,
	cancel: &AtomicBool,
) -> Result<String, ExtractError> {
	let auth = format!("Authorization: Bearer {token}");
	let mut cmd = Command::new("curl");
	cmd.args([
		"-sSL",
		"--fail",
		"--proto",
		"=https",
		"--max-time",
		"15",
		"-A",
		"Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
		"-H",
		&auth,
		"-H",
		"Content-Type: application/json",
		"-X",
		"POST",
		"--data",
		body,
		"--",
		SPOTIFY_PATHFINDER_URL,
	]);
	run_extractor(&mut cmd, cancel, Duration::from_secs(20))
}

struct SpotifyPage {
	title: Option<String>,
	tracks: Vec<Track>,
	raw_len: usize,
	total_count: Option<usize>,
}

fn fetch_spotify_playlist_page(
	id: &str,
	token: &str,
	offset: usize,
	limit: usize,
	cancel: &AtomicBool,
) -> Result<SpotifyPage, ExtractError> {
	if cancel.load(Ordering::Relaxed) {
		return Err(ExtractError::Cancelled);
	}
	let payload = serde_json::json!({
		"variables": {
			"uri": format!("spotify:playlist:{id}"),
			"offset": offset,
			"limit": limit,
			"enableWatchFeedEntrypoint": false
		},
		"operationName": "fetchPlaylist",
		"extensions": {
			"persistedQuery": {
				"version": 1,
				"sha256Hash": SPOTIFY_FETCH_PLAYLIST_HASH
			}
		}
	})
	.to_string();
	let raw = post_spotify_pathfinder(token, &payload, cancel)?;
	let page: serde_json::Value = serde_json::from_str(&raw)
		.map_err(|_| ExtractError::Failed("Spotify プレイリストの応答解析に失敗しました。"))?;
	let Some(pl) = page.pointer("/data/playlistV2") else {
		return Err(ExtractError::Failed(
			"Spotify プレイリストの取得に失敗しました。",
		));
	};
	let title = pl
		.get("name")
		.and_then(|v| v.as_str())
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned);
	let Some(content) = pl.get("content") else {
		return Ok(SpotifyPage {
			title,
			tracks: Vec::new(),
			raw_len: 0,
			total_count: None,
		});
	};
	let total_count = content
		.get("totalCount")
		.and_then(|v| v.as_u64())
		.map(|v| v as usize);
	let items = content
		.get("items")
		.and_then(|v| v.as_array())
		.map(Vec::as_slice)
		.unwrap_or(&[]);
	let mut tracks = Vec::with_capacity(items.len());
	for entry in items {
		parse_spotify_pathfinder_item(entry, &mut tracks);
	}
	Ok(SpotifyPage {
		title,
		tracks,
		raw_len: items.len(),
		total_count,
	})
}

pub fn parse_spotify_pathfinder_item(entry: &serde_json::Value, out: &mut Vec<Track>) {
	let Some(data) = entry.pointer("/itemV2/data") else {
		return;
	};
	let Some(t_name) = data
		.get("name")
		.and_then(|v| v.as_str())
		.map(str::trim)
		.filter(|s| !s.is_empty())
	else {
		return;
	};
	if is_unavailable_title(t_name) {
		return;
	}
	let artists: Vec<&str> = data
		.pointer("/artists/items")
		.and_then(|v| v.as_array())
		.map(|arr| {
			arr.iter()
				.filter_map(|a| {
					a.pointer("/profile/name")
						.and_then(|n| n.as_str())
						.map(str::trim)
						.filter(|s| !s.is_empty())
				})
				.collect()
		})
		.unwrap_or_default();
	let artist = artists.join(", ");
	let duration_secs = data
		.pointer("/trackDuration/totalMilliseconds")
		.and_then(|v| v.as_u64())
		.map(|ms| ((ms + 500) / 1000) as u32)
		.filter(|&s| s > 0);
	let cover = data
		.pointer("/albumOfTrack/coverArt/sources/0/url")
		.and_then(|v| v.as_str())
		.filter(|u| urls::is_safe_https_url(u))
		.map(|u| u.to_owned().into_boxed_str());
	let display = if artist.is_empty() {
		t_name.to_owned()
	} else {
		format!("{artist} - {t_name}")
	};
	out.push(Track::from_search_query(
		artist,
		t_name,
		display,
		duration_secs,
		cover,
	));
}

fn extract_spotify_next_data(html: &str) -> Result<serde_json::Value, ExtractError> {
	let marker = r#"<script id="__NEXT_DATA__""#;
	let start = html
		.find(marker)
		.and_then(|idx| html[idx..].find('>').map(|o| idx + o + 1))
		.ok_or(ExtractError::Failed(
			"Spotify の公開メタデータを取得できませんでした。",
		))?;
	let end = html[start..]
		.find("</script>")
		.map(|o| start + o)
		.ok_or(ExtractError::Failed(
			"Spotify の公開メタデータを解析できませんでした。",
		))?;
	serde_json::from_str(&html[start..end])
		.map_err(|_| ExtractError::Failed("Spotify の公開メタデータ JSON が不正です。"))
}

pub fn parse_spotify_embed_html(
	html: &str,
	is_single: bool,
	canonical_url: String,
) -> Result<LoadedSource, ExtractError> {
	let root = extract_spotify_next_data(html)?;
	parse_spotify_next_data(&root, is_single, canonical_url)
}

fn parse_spotify_next_data(
	root: &serde_json::Value,
	is_single: bool,
	canonical_url: String,
) -> Result<LoadedSource, ExtractError> {
	let entity = root
		.pointer("/props/pageProps/state/data/entity")
		.ok_or(ExtractError::Failed(
			"Spotify のトラック情報が見つかりません（非公開リストは未対応）。",
		))?;

	let title = entity
		.get("name")
		.and_then(|v| v.as_str())
		.filter(|s| !s.is_empty())
		.unwrap_or("Spotify")
		.to_owned();
	let cover = entity
		.pointer("/coverArt/sources/0/url")
		.or_else(|| entity.pointer("/visualIdentity/image/0/url"))
		.and_then(|v| v.as_str())
		.filter(|u| urls::is_safe_https_url(u))
		.map(|u| u.to_owned().into_boxed_str());

	let mut tracks = Vec::new();
	if let Some(list) = entity.get("trackList").and_then(|v| v.as_array())
		&& !list.is_empty()
	{
		for item in list {
			let t_name = item
				.get("title")
				.and_then(|v| v.as_str())
				.map(str::trim)
				.unwrap_or("");
			if t_name.is_empty() || is_unavailable_title(t_name) {
				continue;
			}
			let artist = item
				.get("subtitle")
				.and_then(|v| v.as_str())
				.map(str::trim)
				.unwrap_or("");
			let duration_secs = item
				.get("duration")
				.and_then(|v| v.as_u64())
				.map(|ms| ((ms + 500) / 1000) as u32)
				.filter(|&s| s > 0);
			let display = if artist.is_empty() {
				t_name.to_owned()
			} else {
				format!("{artist} - {t_name}")
			};
			tracks.push(Track::from_search_query(
				artist,
				t_name,
				display,
				duration_secs,
				cover.clone(),
			));
		}
	} else {
		// 単曲（entity.type == "track"）
		let artists: Vec<&str> = entity
			.get("artists")
			.and_then(|v| v.as_array())
			.map(|arr| {
				arr.iter()
					.filter_map(|a| a.get("name").and_then(|n| n.as_str()))
					.collect()
			})
			.unwrap_or_default();
		let artist = artists.join(", ");
		let duration_secs = entity
			.get("duration")
			.and_then(|v| v.as_u64())
			.map(|ms| ((ms + 500) / 1000) as u32)
			.filter(|&s| s > 0);
		let display = if artist.is_empty() {
			title.clone()
		} else {
			format!("{artist} - {title}")
		};
		tracks.push(Track::from_search_query(
			artist,
			title.clone(),
			display,
			duration_secs,
			cover,
		));
	}

	if tracks.is_empty() {
		return Err(ExtractError::Failed(
			"Spotify から再生可能な曲を取得できませんでした。",
		));
	}
	let single = is_single || tracks.len() == 1;
	let (first_page, next_cursor, total_hint) = split_initial_page(tracks);
	Ok(LoadedSource {
		title,
		canonical_url,
		is_single_track: single,
		tracks: first_page,
		next_cursor,
		total_hint,
	})
}

/// Apple Music の公開ページ（JSON-LD）から曲・アルバム・プレイリストを抽出する（APIキー不要）。
fn load_apple_music(
	canonical_url: &str,
	is_single: bool,
	song_id: Option<&str>,
	cancel: &AtomicBool,
) -> Result<LoadedSource, ExtractError> {
	let html = fetch_public_html(canonical_url, cancel)?;
	parse_apple_music_html(&html, is_single, song_id, canonical_url.to_owned())
}

pub fn parse_apple_music_html(
	html: &str,
	is_single: bool,
	song_id: Option<&str>,
	canonical_url: String,
) -> Result<LoadedSource, ExtractError> {
	let mut search_from = 0usize;
	let mut album_title = None::<String>;
	let mut album_artist = None::<String>;
	let mut album_cover = None::<Box<str>>;
	let mut tracks = Vec::new();

	while let Some(rel) = html[search_from..].find("application/ld+json") {
		let pos = search_from + rel;
		let Some(gt) = html[pos..].find('>') else {
			break;
		};
		let body_start = pos + gt + 1;
		let Some(end_rel) = html[body_start..].find("</script>") else {
			break;
		};
		let json_str = html[body_start..body_start + end_rel].trim();
		search_from = body_start + end_rel + 9;

		let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
			continue;
		};
		let ty = val.get("@type").and_then(|v| v.as_str()).unwrap_or("");
		let name = val
			.get("name")
			.and_then(|v| v.as_str())
			.map(str::trim)
			.filter(|s| !s.is_empty());
		if album_title.is_none()
			&& let Some(n) = name
		{
			album_title = Some(n.to_owned());
		}
		if album_cover.is_none() {
			album_cover = val
				.get("image")
				.and_then(|v| {
					v.as_str()
						.or_else(|| v.as_array().and_then(|a| a.first()).and_then(|x| x.as_str()))
				})
				.filter(|u| urls::is_safe_https_url(u))
				.map(|u| u.to_owned().into_boxed_str());
		}
		if album_artist.is_none() {
			album_artist = extract_ld_artist(&val);
		}

		let track_arr = val
			.get("tracks")
			.or_else(|| val.get("track"))
			.and_then(|v| v.as_array());
		if let Some(arr) = track_arr {
			for item in arr {
				let Some(t_name) = item
					.get("name")
					.and_then(|v| v.as_str())
					.map(str::trim)
					.filter(|s| !s.is_empty())
				else {
					continue;
				};
				if let Some(target_id) = song_id {
					let matched = item
						.get("url")
						.and_then(|v| v.as_str())
						.is_some_and(|u| u.ends_with(&format!("/{target_id}")));
					if !matched {
						continue;
					}
				}
				let artist = extract_ld_artist(item)
					.or_else(|| album_artist.clone())
					.unwrap_or_default();
				let dur_secs = item
					.get("duration")
					.and_then(|v| v.as_str())
					.and_then(parse_iso8601_duration_secs);
				let thumb = item
					.pointer("/audio/thumbnailUrl")
					.and_then(|v| v.as_str())
					.filter(|u| urls::is_safe_https_url(u))
					.map(|u| u.to_owned().into_boxed_str())
					.or_else(|| album_cover.clone());
				let display = if artist.is_empty() {
					t_name.to_owned()
				} else {
					format!("{artist} - {t_name}")
				};
				tracks.push(Track::from_search_query(
					artist,
					t_name,
					display,
					dur_secs,
					thumb,
				));
			}
		} else if matches!(ty, "MusicRecording" | "MusicComposition")
			&& let Some(n) = name
		{
			let artist = extract_ld_artist(&val)
				.or_else(|| album_artist.clone())
				.unwrap_or_default();
			let dur_secs = val
				.get("duration")
				.and_then(|v| v.as_str())
				.and_then(parse_iso8601_duration_secs);
			let display = if artist.is_empty() {
				n.to_owned()
			} else {
				format!("{artist} - {n}")
			};
			tracks.push(Track::from_search_query(
				artist,
				n,
				display,
				dur_secs,
				album_cover.clone(),
			));
		}
	}

	if tracks.is_empty()
		&& let Some(t) = album_title.clone()
	{
		let artist = album_artist.unwrap_or_default();
		let display = if artist.is_empty() {
			t.clone()
		} else {
			format!("{artist} - {t}")
		};
		tracks.push(Track::from_search_query(artist, t, display, None, album_cover));
	}

	if tracks.is_empty() {
		return Err(ExtractError::Failed(
			"Apple Music から曲情報を取得できませんでした。",
		));
	}
	let title = album_title.unwrap_or_else(|| tracks[0].title.as_ref().to_owned());
	let single = is_single || tracks.len() == 1;
	let (first_page, next_cursor, total_hint) = split_initial_page(tracks);
	Ok(LoadedSource {
		title,
		canonical_url,
		is_single_track: single,
		tracks: first_page,
		next_cursor,
		total_hint,
	})
}

/// ISO-8601 長さ文字列（例: `PT1M4S`, `PT1H2M30S`）を秒へ変換する。
fn parse_iso8601_duration_secs(raw: &str) -> Option<u32> {
	let s = raw.trim().strip_prefix("PT")?;
	let mut total = 0u32;
	let mut num = 0u32;
	let mut any = false;
	for ch in s.chars() {
		if let Some(d) = ch.to_digit(10) {
			num = num.saturating_mul(10).saturating_add(d);
		} else {
			match ch {
				'H' => {
					total = total.saturating_add(num.saturating_mul(3600));
					num = 0;
					any = true;
				}
				'M' => {
					total = total.saturating_add(num.saturating_mul(60));
					num = 0;
					any = true;
				}
				'S' => {
					total = total.saturating_add(num);
					num = 0;
					any = true;
				}
				_ => return None,
			}
		}
	}
	(any && total > 0).then_some(total)
}

fn extract_ld_artist(val: &serde_json::Value) -> Option<String> {
	for field in ["byArtist", "author", "composer"] {
		if let Some(v) = val.get(field) {
			if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
				return Some(s.to_owned());
			}
			if let Some(s) = v
				.get("name")
				.and_then(|n| n.as_str())
				.map(str::trim)
				.filter(|s| !s.is_empty())
			{
				return Some(s.to_owned());
			}
			if let Some(arr) = v.as_array() {
				let names: Vec<&str> = arr
					.iter()
					.filter_map(|x| {
						x.as_str()
							.or_else(|| x.get("name").and_then(|n| n.as_str()))
					})
					.map(str::trim)
					.filter(|s| !s.is_empty())
					.collect();
				if !names.is_empty() {
					return Some(names.join(", "));
				}
			}
		}
	}
	None
}

/// 外部yt-dlpをストリーミングモードで呼び出して再生リストを全件取得する。
/// `cancel` が立つと子プロセスグループごと停止する。
pub fn load_playlist(
	value: &str,
	cancel: &AtomicBool,
) -> Result<(String, Vec<Track>), ExtractError> {
	let url = urls::playlist_url(value).map_err(ExtractError::Invalid)?;
	let mut cmd = Command::new(YT_DLP);
	cmd
		.args([
			"--ignore-config",
			"--flat-playlist",
			"--lazy-playlist",
			"--no-warnings",
			"--skip-download",
			"--ignore-errors",
			"--socket-timeout",
			"15",
			"--retries",
			"2",
			"--print",
			r#"{"p":%(playlist_title|"")j,"i":%(id|"")j,"t":%(title|"")j,"a":%(availability|"")j}"#,
			"--",
		])
		.arg(&url);
	run_streaming_playlist(&mut cmd, cancel, EXTRACT_TIMEOUT)
}

fn push_compact_line(line: &str, playlist_title: &mut Option<String>, tracks: &mut Vec<Track>) {
	let trimmed = line.trim();
	if trimmed.is_empty() {
		return;
	}
	let Ok(row) = serde_json::from_str::<CompactLine>(trimmed) else {
		return;
	};
	if playlist_title.is_none()
		&& let Some(p) = row.p.filter(|s| !s.is_empty() && s != "NA")
	{
		*playlist_title = Some(p);
	}
	if is_unavailable_status(row.a.as_deref()) {
		return;
	}
	if let Some(raw_title) = row.t.as_deref()
		&& is_unavailable_title(raw_title)
	{
		return;
	}
	let thumb = row
		.th
		.filter(|u| urls::is_safe_https_url(u))
		.map(String::into_boxed_str);
	// 1. YouTube 11文字ID（`u` が未指定または YouTube URL の場合）
	if let Some(id) = row.i.as_deref()
		&& urls::is_track_id(id)
		&& row
			.u
			.as_deref()
			.is_none_or(|u| u.is_empty() || u.contains("youtube.com") || u.contains("youtu.be"))
	{
		let title = row
			.t
			.filter(|s| !s.is_empty() && s != "NA")
			.unwrap_or_else(|| id.to_owned());
		if let Some(mut track) = Track::new(id, title) {
			track.thumbnail = thumb;
			tracks.push(track);
		}
		return;
	}
	// 2. 汎用 HTTPS URL（SoundCloud / Bandcamp / Niconico 等）
	if let Some(remote) = row
		.u
		.filter(|u| urls::is_safe_https_url(u))
	{
		let title = row
			.t
			.filter(|s| !s.is_empty() && s != "NA")
			.or_else(|| row.i.filter(|s| !s.is_empty() && s != "NA"))
			.unwrap_or_else(|| remote.clone());
		tracks.push(Track::from_remote_url(remote, title, thumb));
	}
}

/// 1行ずつ読み取りながら `Track` を構築する（全件バッファリングを回避）。
fn run_streaming_playlist(
	cmd: &mut Command,
	cancel: &AtomicBool,
	timeout: Duration,
) -> Result<(String, Vec<Track>), ExtractError> {
	let (title, tracks, _) = run_streaming_playlist_with_raw(cmd, cancel, timeout)?;
	Ok((title, tracks))
}

fn run_streaming_playlist_with_raw(
	cmd: &mut Command,
	cancel: &AtomicBool,
	timeout: Duration,
) -> Result<(String, Vec<Track>, usize), ExtractError> {
	let (title, tracks, raw_count) = run_streaming_playlist_allow_empty(cmd, cancel, timeout)?;
	if tracks.is_empty() {
		return Err(ExtractError::Failed(
			"再生可能な曲がありません。非公開リスト・ログイン必須の曲は未対応です。",
		));
	}
	Ok((title, tracks, raw_count))
}

fn run_streaming_playlist_allow_empty(
	cmd: &mut Command,
	cancel: &AtomicBool,
	timeout: Duration,
) -> Result<(String, Vec<Track>, usize), ExtractError> {
	use std::os::unix::process::CommandExt;
	cmd
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.process_group(0);
	let mut child = match cmd.spawn() {
		Ok(c) => c,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ExtractError::NotFound),
		Err(_) => {
			return Err(ExtractError::Failed(
				"yt-dlp を起動できません。インストールと実行権限を確認してください",
			));
		}
	};
	let stdout_pipe = child.stdout.take().expect("piped stdout");
	let mut stderr_pipe = child.stderr.take().expect("piped stderr");

	let out_thread = std::thread::spawn(move || {
		let mut reader = BufReader::with_capacity(8 * 1024, stdout_pipe);
		let mut line = String::new();
		let mut playlist_title: Option<String> = None;
		let mut tracks = Vec::new();
		let mut raw_lines = 0usize;
		loop {
			line.clear();
			match reader.read_line(&mut line) {
				Ok(0) | Err(_) => break,
				Ok(_) => {
					if !line.trim().is_empty() {
						raw_lines += 1;
					}
					push_compact_line(&line, &mut playlist_title, &mut tracks);
				}
			}
		}
		tracks.shrink_to_fit();
		(playlist_title, tracks, raw_lines)
	});
	// stderrは破棄するが、パイプが詰まらないよう少量バッファで読み切る
	let err_thread = std::thread::spawn(move || {
		let mut sink = [0u8; 4096];
		while matches!(stderr_pipe.read(&mut sink), Ok(n) if n > 0) {}
	});

	let deadline = Instant::now() + timeout;
	let status = loop {
		if cancel.load(Ordering::Relaxed) {
			kill_group(&mut child, true);
			let _ = out_thread.join();
			let _ = err_thread.join();
			return Err(ExtractError::Cancelled);
		}
		match child.try_wait() {
			Ok(Some(status)) if out_thread.is_finished() && err_thread.is_finished() => {
				break status;
			}
			Ok(Some(_)) | Ok(None) => {}
			Err(_) => {
				kill_group(&mut child, true);
				let _ = out_thread.join();
				let _ = err_thread.join();
				return Err(ExtractError::Failed("yt-dlp の実行に失敗しました"));
			}
		}
		if Instant::now() >= deadline {
			kill_group(&mut child, false);
			let _ = out_thread.join();
			let _ = err_thread.join();
			return Err(ExtractError::Timeout);
		}
		std::thread::sleep(Duration::from_millis(50));
	};
	kill_group(&mut child, true);
	let (playlist_title, tracks, raw_lines) = out_thread.join().unwrap_or_default();
	let _ = err_thread.join();
	if !status.success() && tracks.is_empty() && raw_lines == 0 {
		return Err(ExtractError::Failed(
			"再生リストを取得できません。公開設定・通信・yt-dlpの更新を確認してください。",
		));
	}
	Ok((
		playlist_title.unwrap_or_else(|| "Playlist".to_owned()),
		tracks,
		raw_lines,
	))
}

/// コマンドを独立プロセスグループで実行し、キャンセル・タイムアウト時に
/// グループごと確実に停止して標準出力を返す。
pub fn run_extractor(
	cmd: &mut Command,
	cancel: &AtomicBool,
	timeout: Duration,
) -> Result<String, ExtractError> {
	use std::os::unix::process::CommandExt;
	cmd
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.process_group(0);
	let mut child = match cmd.spawn() {
		Ok(c) => c,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ExtractError::NotFound),
		Err(_) => {
			return Err(ExtractError::Failed(
				"yt-dlp を起動できません。インストールと実行権限を確認してください",
			));
		}
	};
	let mut stdout_pipe = child.stdout.take().expect("piped stdout");
	let mut stderr_pipe = child.stderr.take().expect("piped stderr");
	let out_thread = std::thread::spawn(move || {
		let mut buf = Vec::new();
		let _ = stdout_pipe.read_to_end(&mut buf);
		buf
	});
	// stderrは破棄するが、パイプが詰まらないよう少量バッファで読み切る
	let err_thread = std::thread::spawn(move || {
		let mut sink = [0u8; 4096];
		while matches!(stderr_pipe.read(&mut sink), Ok(n) if n > 0) {}
	});

	let deadline = Instant::now() + timeout;
	let status = loop {
		if cancel.load(Ordering::Relaxed) {
			kill_group(&mut child, true);
			let _ = out_thread.join();
			let _ = err_thread.join();
			return Err(ExtractError::Cancelled);
		}
		match child.try_wait() {
			Ok(Some(status)) if out_thread.is_finished() && err_thread.is_finished() => {
				break status;
			}
			Ok(Some(_)) => {}
			Ok(None) => {}
			Err(_) => {
				kill_group(&mut child, true);
				let _ = out_thread.join();
				let _ = err_thread.join();
				return Err(ExtractError::Failed("yt-dlp の実行に失敗しました"));
			}
		}
		if Instant::now() >= deadline {
			kill_group(&mut child, false);
			let _ = out_thread.join();
			let _ = err_thread.join();
			return Err(ExtractError::Timeout);
		}
		std::thread::sleep(Duration::from_millis(50));
	};
	// EOF does not guarantee that all descendants have exited.
	kill_group(&mut child, true);
	let stdout = out_thread.join().unwrap_or_default();
	let _ = err_thread.join();
	if status.success() {
		let text = String::from_utf8(stdout)
			.unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned());
		Ok(text)
	} else {
		Err(ExtractError::Failed(
			"再生リストを取得できません。公開設定・通信・yt-dlpの更新を確認してください。",
		))
	}
}

/// SIGTERM→最大1秒待機→SIGKILL でプロセスグループを停止する。
fn kill_group(child: &mut std::process::Child, immediate: bool) {
	let pid = child.id() as libc::pid_t;
	unsafe {
		if immediate {
			libc::kill(-pid, libc::SIGKILL);
		} else {
			libc::kill(-pid, libc::SIGTERM);
		}
	}
	let deadline = Instant::now() + Duration::from_secs(1);
	loop {
		if immediate {
			break;
		}
		let exited = child.try_wait().map(|s| s.is_some()).unwrap_or(false);
		// A descendant can retain the pipes after the group leader exits.
		let group_alive = unsafe { libc::kill(-pid, 0) == 0 };
		if exited && !group_alive {
			break;
		}
		if Instant::now() >= deadline {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			break;
		}
		std::thread::sleep(Duration::from_millis(50));
	}
	let _ = child.wait();
}

/// yt-dlpの `--dump-single-json` 出力を型付きデシリアライズで解析する（DOM構築なし・上限なし）。
pub fn parse_playlist(json: &str) -> Result<(String, Vec<Track>), ExtractError> {
	let failed = ExtractError::Failed("再生リストを取得できません。yt-dlpの更新を確認してください。");
	let Ok(data) = serde_json::from_str::<RawPlaylist>(json) else {
		return Err(failed);
	};
	let title = data
		.title
		.filter(|s| !s.is_empty())
		.unwrap_or_else(|| "Playlist".to_owned());
	let mut tracks = Vec::with_capacity(data.entries.len());
	for entry in data.entries.into_iter().flatten() {
		if is_unavailable_status(entry.availability.as_deref()) {
			continue;
		}
		let Some(id) = entry.id else {
			continue;
		};
		if let Some(raw_title) = entry.title.as_deref()
			&& is_unavailable_title(raw_title)
		{
			continue;
		}
		let track_title = entry
			.title
			.filter(|s| !s.is_empty())
			.unwrap_or_else(|| id.clone());
		if let Some(track) = Track::new(&id, track_title) {
			tracks.push(track);
		}
	}
	tracks.shrink_to_fit();
	if tracks.is_empty() {
		return Err(ExtractError::Failed(
			"再生可能な曲がありません。非公開リスト・ログイン必須の曲は未対応です。",
		));
	}
	Ok((title, tracks))
}

/// ストリーミング1行JSON群を解析する（テスト・補助用）。
pub fn parse_playlist_lines(lines: &str) -> Result<(String, Vec<Track>), ExtractError> {
	let mut playlist_title = None;
	let mut tracks = Vec::new();
	for line in lines.lines() {
		push_compact_line(line, &mut playlist_title, &mut tracks);
	}
	tracks.shrink_to_fit();
	if tracks.is_empty() {
		return Err(ExtractError::Failed(
			"再生可能な曲がありません。非公開リスト・ログイン必須の曲は未対応です。",
		));
	}
	Ok((
		playlist_title.unwrap_or_else(|| "Playlist".to_owned()),
		tracks,
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn timeout_covers_inherited_stdout_and_stderr() {
		for redirect in ["2>/dev/null", ">/dev/null"] {
			let mut cmd = Command::new("sh");
			cmd.args(["-c", &format!("trap '' TERM; sleep 5 {redirect} & exit 0")]);
			let start = Instant::now();
			let result = run_extractor(
				&mut cmd,
				&AtomicBool::new(false),
				Duration::from_millis(200),
			);
			assert!(matches!(result, Err(ExtractError::Timeout)));
			assert!(start.elapsed() < Duration::from_secs(3));
		}
	}

	#[test]
	fn cancellation_covers_inherited_pipes() {
		let cancel = AtomicBool::new(false);
		std::thread::scope(|scope| {
			scope.spawn(|| {
				std::thread::sleep(Duration::from_millis(300));
				cancel.store(true, Ordering::Relaxed);
			});
			let mut cmd = Command::new("sh");
			cmd.args(["-c", "trap '' TERM; sleep 5 & exit 0"]);
			let start = Instant::now();
			let result = run_extractor(&mut cmd, &cancel, Duration::from_secs(10));
			assert!(matches!(result, Err(ExtractError::Cancelled)));
			assert!(start.elapsed() < Duration::from_secs(3));
		});
	}

	#[test]
	fn collects_output_after_leader_exits() {
		let mut cmd = Command::new("sh");
		cmd.args(["-c", "(sleep 0.2; printf late) & exit 0"]);
		assert_eq!(
			run_extractor(&mut cmd, &AtomicBool::new(false), Duration::from_secs(3)).unwrap(),
			"late"
		);
	}

	#[test]
	fn parse_filters_invalid_entries() {
		let json = r#"{"title": "Test", "entries": [
            null,
            {"id": "abcdefghijk", "title": "Song"},
            {"id": "file:///etc/passwd"},
            {"id": 123},
            {"title": "no id"}
        ]}"#;
		let (title, tracks) = parse_playlist(json).unwrap();
		assert_eq!(title, "Test");
		assert_eq!(tracks.len(), 1);
		assert_eq!(tracks[0].url(), "https://www.youtube.com/watch?v=abcdefghijk");
		assert_eq!(&*tracks[0].title, "Song");
	}

	#[test]
	fn parse_falls_back_to_id_for_missing_title() {
		let json = r#"{"entries": [{"id": "abcdefghijk", "title": ""}, {"id": "12345678901"}]}"#;
		let (title, tracks) = parse_playlist(json).unwrap();
		assert_eq!(title, "Playlist");
		assert_eq!(&*tracks[0].title, "abcdefghijk");
		assert_eq!(&*tracks[1].title, "12345678901");
	}

	#[test]
	fn empty_list_reports_failure() {
		assert!(parse_playlist(r#"{"entries": []}"#).is_err());
		assert!(parse_playlist("{}").is_err());
	}

	#[test]
	fn unlimited_playlist_keeps_every_entry() {
		// 2000曲超えのリストが丸ごと保持されることを検証する（旧実装は2000で打ち切り）
		let entries: Vec<String> = (0..5000)
			.map(|i| format!(r#"{{"id": "{:011}", "title": "Song {}"}}"#, i, i))
			.collect();
		let json = format!(r#"{{"title": "Big", "entries": [{}]}}"#, entries.join(","));
		let (title, tracks) = parse_playlist(&json).unwrap();
		assert_eq!(title, "Big");
		assert_eq!(tracks.len(), 5000);
		assert_eq!(
			tracks[4999].url(),
			"https://www.youtube.com/watch?v=00000004999"
		);
	}

	#[test]
	fn streaming_lines_parses_compact_format() {
		let input = concat!(
			r#"{"p":"My Mix","i":"abcdefghijk","t":"Song \"1\""}"#,
			"\n",
			r#"{"p":"My Mix","i":"bad","t":"Skip"}"#,
			"\n",
			r#"{"p":null,"i":"12345678901","t":"NA"}"#,
			"\n",
		);
		let (title, tracks) = parse_playlist_lines(input).unwrap();
		assert_eq!(title, "My Mix");
		assert_eq!(tracks.len(), 2);
		assert_eq!(&*tracks[0].title, "Song \"1\"");
		assert_eq!(&*tracks[1].title, "12345678901");
		assert_eq!(
			tracks[0].thumbnail_url().as_deref(),
			Some("https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg")
		);
	}

	#[test]
	fn parses_spotify_apple_and_local_sources() {
		let sp_html = r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"My Album","type":"album","coverArt":{"sources":[{"url":"https://i.scdn.co/image/abc"}]},"trackList":[{"title":"Track A","subtitle":"Artist 1"},{"title":"Track B","subtitle":"Artist 2"}]}}}}}}</script></html>"#;
		let sp = parse_spotify_embed_html(sp_html, false, "https://open.spotify.com/album/abc".into()).unwrap();
		assert_eq!(sp.title, "My Album");
		assert_eq!(sp.tracks.len(), 2);
		assert_eq!(&*sp.tracks[0].title, "Artist 1 - Track A");
		assert_eq!(sp.tracks[0].thumbnail_url().as_deref(), Some("https://i.scdn.co/image/abc"));

		let am_html = r#"<html><script type="application/ld+json">{"@type":"MusicAlbum","name":"DSOTM","byArtist":{"name":"Pink Floyd"},"image":"https://is1-ssl.mzstatic.com/art.jpg","tracks":[{"@type":"MusicRecording","name":"Time","url":"https://music.apple.com/us/song/time/1001"},{"@type":"MusicRecording","name":"Money","url":"https://music.apple.com/us/song/money/1002"}]}</script></html>"#;
		let am = parse_apple_music_html(am_html, false, None, "https://music.apple.com/us/album/dsotm/1".into()).unwrap();
		assert_eq!(am.tracks.len(), 2);
		assert_eq!(&*am.tracks[1].title, "Pink Floyd - Money");
		let am_single = parse_apple_music_html(am_html, true, Some("1002"), "https://music.apple.com/us/album/dsotm/1?i=1002".into()).unwrap();
		assert!(am_single.is_single_track);
		assert_eq!(am_single.tracks.len(), 1);
		assert_eq!(&*am_single.tracks[0].title, "Pink Floyd - Money");

		let dir = std::env::temp_dir().join(format!("eco-local-{}", rand::random::<u64>()));
		std::fs::create_dir_all(&dir).unwrap();
		std::fs::write(dir.join("01_first.mp3"), b"dummy").unwrap();
		std::fs::write(dir.join("02_second.flac"), b"dummy").unwrap();
		std::fs::write(dir.join("notes.txt"), b"ignore").unwrap();
		let loaded = load_local_path(&dir, dir.to_string_lossy().into_owned()).unwrap();
		assert_eq!(loaded.tracks.len(), 2);
		assert_eq!(&*loaded.tracks[0].title, "01_first");
		assert_eq!(&*loaded.tracks[1].title, "02_second");
		std::fs::remove_dir_all(&dir).ok();
	}

	#[test]
	fn buffered_page_cursor_loads_100_at_a_time() {
		let all: Vec<Track> = (0..250)
			.map(|i| Track::new(&format!("{i:011}"), format!("Song {i}")).unwrap())
			.collect();
		let (p1, cur1, total) = split_initial_page(all);
		assert_eq!(p1.len(), PAGE_SIZE);
		assert_eq!(total, Some(250));
		let p2 = load_next_page(cur1.unwrap(), &AtomicBool::new(false)).unwrap();
		assert_eq!(p2.tracks.len(), PAGE_SIZE);
		assert_eq!(&*p2.tracks[0].title, "Song 100");
		let p3 = load_next_page(p2.next_cursor.unwrap(), &AtomicBool::new(false)).unwrap();
		assert_eq!(p3.tracks.len(), 50);
		assert!(p3.next_cursor.is_none());
	}

	#[test]
	fn filters_deleted_and_private_videos() {
		let lines = concat!(
			r#"{"p":"Fav","i":"11111111111","t":"[Deleted video]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"22222222222","t":"[Private video]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"33333333333","t":"[Deleted Video]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"44444444444","t":"[Private Video]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"55555555555","t":"[Unavailable video]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"66666666666","t":"削除された動画","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"77777777777","t":"[非公開動画]","a":null}"#,
			"\n",
			r#"{"p":"Fav","i":"88888888888","t":"Secret Track","a":"private"}"#,
			"\n",
			r#"{"p":"Fav","i":"99999999999","t":"Members Only","a":"subscriber_only"}"#,
			"\n",
			r#"{"p":"Fav","i":"abcdefghijk","t":"Playable Song","a":"public"}"#,
			"\n",
		);
		let (title, tracks) = parse_playlist_lines(lines).unwrap();
		assert_eq!(title, "Fav");
		assert_eq!(tracks.len(), 1);
		assert_eq!(tracks[0].id_str(), "abcdefghijk");
		assert_eq!(&*tracks[0].title, "Playable Song");

		let json = r#"{"title":"Fav","entries":[
			{"id":"11111111111","title":"[Deleted video]"},
			{"id":"22222222222","title":"[Private video]"},
			{"id":"33333333333","title":"Members","availability":"needs_auth"},
			{"id":"abcdefghijk","title":"Playable Song","availability":"public"}
		]}"#;
		let (_, parsed) = parse_playlist(json).unwrap();
		assert_eq!(parsed.len(), 1);
		assert_eq!(parsed[0].id_str(), "abcdefghijk");
	}
}
