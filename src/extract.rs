//! yt-dlpサブプロセスによる再生リスト取得。`core.py` の `extract_process` /
//! `load_playlist` 相当。曲数の上限は設けない（旧実装の2000曲制限を廃止）。
//! 省メモリ化: `--lazy-playlist` + 1行ずつのストリーミング解析により、巨大リストでも
//! パース時のピークメモリをO(1)に抑え、`Track`本体も固定長ID+`Box<str>`で保持する。

use crate::urls;
use serde::de::{self, Deserializer, Visitor};
use serde::Deserialize;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 無制限に取得するためのタイムアウト。旧実装の150秒は2000曲基準だった。
pub const EXTRACT_TIMEOUT: Duration = Duration::from_secs(600);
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

/// 省メモリな曲情報: 11バイトの動画IDをインライン保持し、URL文字列の重複ヒープ確保を省く。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
	pub title: Box<str>,
	pub id: [u8; 11],
}

impl Track {
	pub fn new(id: &str, title: impl Into<Box<str>>) -> Option<Self> {
		let id = urls::parse_track_id(id)?;
		Some(Self {
			title: title.into(),
			id,
		})
	}

	/// 11文字のASCII動画IDを文字列スライスとして返す。
	#[inline]
	pub fn id_str(&self) -> &str {
		// Safety: `Track::new` / `urls::parse_track_id` guarantees ASCII bytes.
		std::str::from_utf8(&self.id).unwrap_or("")
	}

	/// 再生URLを組み立てる。
	pub fn url(&self) -> String {
		format!("https://www.youtube.com/watch?v={}", self.id_str())
	}

	/// ヒープ確保なしでm3uへ1行書き出す。
	pub fn write_url_line(&self, w: &mut impl Write) -> std::io::Result<()> {
		w.write_all(b"https://www.youtube.com/watch?v=")?;
		w.write_all(&self.id)?;
		w.write_all(b"\n")
	}

	/// サムネイルURLを組み立てる。
	pub fn thumbnail_url(&self) -> String {
		format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", self.id_str())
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
	t: Option<String>,
	#[serde(default, deserialize_with = "deserialize_opt_string")]
	a: Option<String>,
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
	let Some(id) = row.i else {
		return;
	};
	if let Some(raw_title) = row.t.as_deref()
		&& is_unavailable_title(raw_title)
	{
		return;
	}
	let title = row
		.t
		.filter(|s| !s.is_empty() && s != "NA")
		.unwrap_or_else(|| id.clone());
	if let Some(track) = Track::new(&id, title) {
		tracks.push(track);
	}
}

/// 1行ずつ読み取りながら `Track` を構築する（全件バッファリングを回避）。
fn run_streaming_playlist(
	cmd: &mut Command,
	cancel: &AtomicBool,
	timeout: Duration,
) -> Result<(String, Vec<Track>), ExtractError> {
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
		loop {
			line.clear();
			match reader.read_line(&mut line) {
				Ok(0) | Err(_) => break,
				Ok(_) => push_compact_line(&line, &mut playlist_title, &mut tracks),
			}
		}
		tracks.shrink_to_fit();
		(playlist_title, tracks)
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
	let (playlist_title, tracks) = out_thread.join().unwrap_or_default();
	let _ = err_thread.join();
	if !status.success() && tracks.is_empty() {
		return Err(ExtractError::Failed(
			"再生リストを取得できません。公開設定・通信・yt-dlpの更新を確認してください。",
		));
	}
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
			tracks[0].thumbnail_url(),
			"https://i.ytimg.com/vi/abcdefghijk/mqdefault.jpg"
		);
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
