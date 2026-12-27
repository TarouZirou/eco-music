//! 単一トラックの音声ストリームURL・メタデータを解決する（YouTube / SoundCloud / Bandcamp / 検索クエリ / ローカル）。

use crate::extract::{Track, TrackSource};
use crate::urls;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);

/// `googlevideo.com` URL の `ip=` 署名に対応する IP バージョン。
/// デュアルスタック環境で IPv6 署名 URL へ IPv4 接続すると 403 になるため厳密に一致させる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpFamily {
	Any,
	V4,
	V6,
}

#[derive(Debug, Clone)]
pub struct ResolvedTrack {
	pub key: String,
	pub title: String,
	pub stream_url: String,
	pub local_path: Option<PathBuf>,
	pub thumbnail_url: Option<String>,
	pub user_agent: Option<String>,
	pub ip_family: IpFamily,
	pub is_webm_opus: bool,
	pub duration_secs: Option<f64>,
	pub content_length: Option<u64>,
}

#[derive(Deserialize)]
struct YtdlpTrackJson {
	url: Option<String>,
	title: Option<String>,
	ext: Option<String>,
	acodec: Option<String>,
	duration: Option<f64>,
	filesize: Option<u64>,
	filesize_approx: Option<u64>,
	thumbnail: Option<String>,
	http_headers: Option<HashMap<String, String>>,
}

/// 任意の `Track`（YouTube / SoundCloud / Bandcamp / Spotify・Apple検索 / ローカル）を解決する。
pub fn resolve_track_source(
	track: &Track,
	cancel: &AtomicBool,
) -> Result<ResolvedTrack, &'static str> {
	if cancel.load(Ordering::Relaxed) {
		return Err("キャンセルされました");
	}
	match &track.source {
		TrackSource::LocalFile(path) => {
			if !path.is_file() {
				return Err("ローカルファイルが見つかりません");
			}
			Ok(ResolvedTrack {
				key: track.key(),
				title: track.title.as_ref().to_owned(),
				stream_url: String::new(),
				local_path: Some(path.to_path_buf()),
				thumbnail_url: track.thumbnail_url(),
				user_agent: None,
				ip_family: IpFamily::Any,
				is_webm_opus: false,
				duration_secs: probe_local_duration(path),
				content_length: None,
			})
		}
		TrackSource::YouTube(id) => {
			let id_str = std::str::from_utf8(id).map_err(|_| "不正な動画IDです")?;
			if !urls::is_track_id(id_str) {
				return Err("不正な動画IDです");
			}
			let target = format!("https://www.youtube.com/watch?v={id_str}");
			resolve_via_ytdlp(
				track.key(),
				&target,
				track.title.as_ref(),
				track.thumbnail_url(),
				cancel,
			)
		}
		TrackSource::RemoteUrl(url) => {
			if !urls::is_safe_https_url(url) {
				return Err("安全な音声URLではありません");
			}
			resolve_via_ytdlp(
				track.key(),
				url,
				track.title.as_ref(),
				track.thumbnail_url(),
				cancel,
			)
		}
		TrackSource::SearchQuery {
			artist,
			title,
			expected_duration_secs,
		} => resolve_search_match(
			track.key(),
			artist,
			title,
			*expected_duration_secs,
			track.title.as_ref(),
			track.thumbnail_url(),
			cancel,
		),
	}
}

#[derive(Debug, Clone, Deserialize)]
struct SearchCandidate {
	#[serde(default)]
	id: String,
	#[serde(default)]
	title: String,
	#[serde(default)]
	channel: String,
	#[serde(default)]
	uploader: String,
	#[serde(default)]
	dur: f64,
}

/// Spotify / Apple Music 等の `(artist, title, expected_duration_secs)` に最も一致する
/// YouTube 動画候補を上位 6 件からスコアリング選定し、別曲・ライブ映像の誤再生を防ぐ。
fn resolve_search_match(
	key: String,
	artist: &str,
	title: &str,
	expected_duration_secs: Option<u32>,
	display_title: &str,
	fallback_thumb: Option<String>,
	cancel: &AtomicBool,
) -> Result<ResolvedTrack, &'static str> {
	let query = if artist.is_empty() {
		title.to_owned()
	} else {
		format!("{artist} - {title}")
	};
	let search_spec = format!("ytsearch6:{query}");
	let candidates = fetch_search_candidates(&search_spec, cancel);
	if cancel.load(Ordering::Relaxed) {
		return Err("キャンセルされました");
	}
	if let Some(best_id) = pick_best_search_candidate(&candidates, artist, title, expected_duration_secs)
	{
		let watch_url = format!("https://www.youtube.com/watch?v={best_id}");
		return resolve_via_ytdlp(key, &watch_url, display_title, fallback_thumb, cancel);
	}
	let fallback_spec = format!("ytsearch1:{query}");
	resolve_via_ytdlp(key, &fallback_spec, display_title, fallback_thumb, cancel)
}

fn fetch_search_candidates(search_spec: &str, cancel: &AtomicBool) -> Vec<SearchCandidate> {
	let mut cmd = Command::new("yt-dlp");
	cmd
		.args([
			"--ignore-config",
			"--flat-playlist",
			"--no-warnings",
			"--socket-timeout",
			"12",
			"--print",
			r#"{"id":%(id|"")j,"title":%(title|"")j,"channel":%(channel|"")j,"uploader":%(uploader|"")j,"dur":%(duration|0)j}"#,
			"--",
			search_spec,
		])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);
	let Ok(mut child) = cmd.spawn() else {
		return Vec::new();
	};
	let Some(mut stdout) = child.stdout.take() else {
		let _ = child.kill();
		let _ = child.wait();
		return Vec::new();
	};
	let reader = std::thread::spawn(move || {
		let mut buf = Vec::with_capacity(4096);
		let _ = stdout.read_to_end(&mut buf);
		buf
	});
	let deadline = Instant::now() + Duration::from_secs(15);
	let pid = child.id() as libc::pid_t;
	loop {
		if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = reader.join();
			return Vec::new();
		}
		match child.try_wait() {
			Ok(Some(_)) if reader.is_finished() => break,
			Ok(Some(_)) | Ok(None) => {}
			Err(_) => {
				unsafe {
					libc::kill(-pid, libc::SIGKILL);
				}
				let _ = child.wait();
				let _ = reader.join();
				return Vec::new();
			}
		}
		std::thread::sleep(Duration::from_millis(20));
	}
	let raw = reader.join().unwrap_or_default();
	let text = String::from_utf8_lossy(&raw);
	text.lines()
		.filter_map(|line| serde_json::from_str::<SearchCandidate>(line.trim()).ok())
		.filter(|c| urls::is_track_id(&c.id))
		.collect()
}

fn tokenize_words(s: &str) -> Vec<String> {
	let mut words = Vec::new();
	let mut cur = String::new();
	for ch in s.chars() {
		if ch.is_alphanumeric() {
			for lc in ch.to_lowercase() {
				cur.push(lc);
			}
		} else if !cur.is_empty() {
			words.push(std::mem::take(&mut cur));
		}
	}
	if !cur.is_empty() {
		words.push(cur);
	}
	words
}

/// 候補動画群から `(artist, title, expected_duration_secs)` に最も忠実な動画 ID を選ぶ。
fn pick_best_search_candidate(
	candidates: &[SearchCandidate],
	artist: &str,
	title: &str,
	expected_duration_secs: Option<u32>,
) -> Option<String> {
	if candidates.is_empty() {
		return None;
	}
	// 括弧内のリマスター表記等を除いた中核タイトル語も抽出
	let core_title = title
		.split(['(', '[', '—', '–'])
		.next()
		.unwrap_or(title)
		.split(" - ")
		.next()
		.unwrap_or(title);
	let title_words = tokenize_words(core_title);
	let artist_words = tokenize_words(artist);
	let req_lower = title.to_lowercase();

	const UNWANTED: [&str; 10] = [
		"live",
		"cover",
		"remix",
		"karaoke",
		"nightcore",
		"slowed",
		"reaction",
		"tutorial",
		"lesson",
		"concert",
	];

	let mut best: Option<(i32, &str)> = None;
	for (rank, cand) in candidates.iter().enumerate() {
		let cand_title_lower = cand.title.to_lowercase();
		let cand_title_words = tokenize_words(&cand.title);
		let cand_chan_lower = format!("{} {}", cand.channel, cand.uploader).to_lowercase();
		let cand_chan_words = tokenize_words(&cand_chan_lower);

		let mut score: i32 = 12 - (rank as i32 * 2);

		// 1. 曲名の一致度（別曲誤爆を防ぐ最重要項目）
		if !title_words.is_empty() {
			let matched = title_words
				.iter()
				.filter(|w| {
					cand_title_words.contains(w) || cand_title_lower.contains(w.as_str())
				})
				.count();
			let ratio = matched as f64 / title_words.len() as f64;
			if ratio >= 0.99 {
				score += 50;
			} else if ratio >= 0.6 {
				score += (ratio * 35.0) as i32;
			} else if ratio == 0.0 {
				score -= 80;
			} else {
				score -= 35;
			}
		}

		// 2. アーティスト名の一致＋公式 Topic チャンネル優遇
		if !artist_words.is_empty() {
			let in_chan = artist_words
				.iter()
				.filter(|w| cand_chan_words.contains(w) || cand_chan_lower.contains(w.as_str()))
				.count();
			let in_title = artist_words
				.iter()
				.filter(|w| cand_title_words.contains(w) || cand_title_lower.contains(w.as_str()))
				.count();
			if in_chan > 0 {
				score += 25;
				if cand_chan_lower.contains("topic") {
					score += 15;
				}
			} else if in_title > 0 {
				score += 15;
			}
		}

		// 3. 再生時間の一致度（Spotify / Apple Music の長さと大幅乖離するライブ・メドレーを排除）
		if let Some(exp) = expected_duration_secs
			&& cand.dur > 5.0
		{
			let exp_f = exp as f64;
			let diff = (cand.dur - exp_f).abs();
			let ratio = cand.dur / exp_f;
			if diff <= 6.0 {
				score += 40;
			} else if diff <= 18.0 {
				score += 25;
			} else if diff <= 40.0 && (0.8..=1.25).contains(&ratio) {
				score += 10;
			} else if diff > 90.0 || !(0.6..=1.55).contains(&ratio) {
				score -= 45;
			}
		}

		// 4. 元曲名に含まれない Live / Cover / Remix 等を減点
		for bad in UNWANTED {
			if !req_lower.contains(bad) && cand_title_words.iter().any(|w| w == bad) {
				score -= 28;
			}
		}

		if best.is_none_or(|(s, _)| score > s) {
			best = Some((score, cand.id.as_str()));
		}
	}
	best.map(|(_, id)| id.to_owned())
}

/// ローカル音声ファイルの再生時間を `ffprobe` があれば軽量に取得する（失敗時は `None`）。
fn probe_local_duration(path: &std::path::Path) -> Option<f64> {
	let out = Command::new("ffprobe")
		.args([
			"-v",
			"error",
			"-show_entries",
			"format=duration",
			"-of",
			"default=noprint_wrappers=1:nokey=1",
		])
		.arg(path)
		.stdin(Stdio::null())
		.stderr(Stdio::null())
		.output()
		.ok()?;
	if !out.status.success() {
		return None;
	}
	let s = std::str::from_utf8(&out.stdout).ok()?.trim();
	s.parse::<f64>().ok().filter(|d| d.is_finite() && *d > 0.0)
}

fn resolve_via_ytdlp(
	key: String,
	target: &str,
	fallback_title: &str,
	fallback_thumb: Option<String>,
	cancel: &AtomicBool,
) -> Result<ResolvedTrack, &'static str> {
	if cancel.load(Ordering::Relaxed) {
		return Err("キャンセルされました");
	}
	let mut cmd = Command::new("yt-dlp");
	cmd
		.args([
			"--ignore-config",
			"--no-warnings",
			"--no-playlist",
			"-f",
			"bestaudio[ext=webm][acodec*=opus][abr<=128]/bestaudio[ext=webm][acodec*=opus]/bestaudio[acodec*=opus]/bestaudio",
			"-j",
			"--socket-timeout",
			"15",
			"--retries",
			"2",
			"--",
			target,
		])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);

	let mut child = cmd
		.spawn()
		.map_err(|_| "yt-dlp を起動できません。インストールを確認してください。")?;
	let mut stdout = child.stdout.take().ok_or("yt-dlp の出力を取得できません")?;
	let reader = std::thread::spawn(move || {
		let mut buf = Vec::with_capacity(16 * 1024);
		let _ = stdout.read_to_end(&mut buf);
		buf
	});

	let deadline = Instant::now() + RESOLVE_TIMEOUT;
	let pid = child.id() as libc::pid_t;
	let status = loop {
		if cancel.load(Ordering::Relaxed) {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = reader.join();
			return Err("キャンセルされました");
		}
		match child.try_wait() {
			Ok(Some(st)) if reader.is_finished() => break st,
			Ok(Some(_)) | Ok(None) => {}
			Err(_) => {
				unsafe {
					libc::kill(-pid, libc::SIGKILL);
				}
				let _ = child.wait();
				let _ = reader.join();
				return Err("音声URLの取得に失敗しました");
			}
		}
		if Instant::now() >= deadline {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = reader.join();
			return Err("音声URLの取得がタイムアウトしました");
		}
		std::thread::sleep(Duration::from_millis(25));
	};

	let raw = reader.join().unwrap_or_default();
	if !status.success() || raw.is_empty() {
		return Err("この曲を再生できません。次の曲へ進みます。");
	}
	let first_line = raw.split(|&b| b == b'\n').next().unwrap_or(&raw);
	let parsed: YtdlpTrackJson = serde_json::from_slice(first_line)
		.map_err(|_| "音声メタデータの解析に失敗しました。")?;
	let stream_url = parsed
		.url
		.filter(|u| u.starts_with("https://"))
		.ok_or("安全な音声URLを取得できません")?;
	let user_agent = parsed
		.http_headers
		.and_then(|mut h| h.remove("User-Agent").or_else(|| h.remove("user-agent")));
	let ip_family = detect_ip_family(&stream_url);
	let is_webm_opus = parsed.ext.as_deref() == Some("webm")
		&& parsed
			.acodec
			.as_deref()
			.is_some_and(|c| c.contains("opus"));
	let content_length = parsed
		.filesize
		.or_else(|| parse_clen_from_url(&stream_url))
		.or(parsed.filesize_approx);
	let thumbnail_url = fallback_thumb.or_else(|| {
		parsed
			.thumbnail
			.filter(|u| urls::is_safe_https_url(u))
	});
	// 検索解決時は元の Spotify / Apple Music タイトルを優先しつつ、空なら yt-dlp タイトルを採用
	let title = if !fallback_title.is_empty() && !urls::is_track_id(fallback_title) {
		fallback_title.to_owned()
	} else {
		parsed
			.title
			.filter(|t| !t.is_empty())
			.unwrap_or_else(|| fallback_title.to_owned())
	};
	Ok(ResolvedTrack {
		key,
		title,
		stream_url,
		local_path: None,
		thumbnail_url,
		user_agent,
		ip_family,
		is_webm_opus,
		duration_secs: parsed.duration.filter(|d| d.is_finite() && *d > 0.0),
		content_length,
	})
}

/// URL の `ip=` パラメータから署名対象 IP ファミリ（IPv4/IPv6）を判定する。
pub fn detect_ip_family(url: &str) -> IpFamily {
	let Some((_, query)) = url.split_once('?') else {
		return IpFamily::Any;
	};
	for pair in query.split('&') {
		if let Some(val) = pair.strip_prefix("ip=") {
			if val.contains("%3A") || val.contains("%3a") || val.contains(':') {
				return IpFamily::V6;
			}
			if val.contains('.') {
				return IpFamily::V4;
			}
		}
	}
	IpFamily::Any
}

/// YouTube URL 内の `clen=<bytes>` クエリパラメータから正確なバイト長を取り出す。
fn parse_clen_from_url(url: &str) -> Option<u64> {
	let query = url.split_once('?')?.1;
	for pair in query.split('&') {
		if let Some(val) = pair.strip_prefix("clen=")
			&& let Ok(n) = val.parse::<u64>()
			&& n > 0
		{
			return Some(n);
		}
	}
	None
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extracts_clen_and_ip_family_from_googlevideo_url() {
		let v6 = "https://rr3.googlevideo.com/videoplayback?ip=240f%3A122%3Ae200&clen=4835509";
		assert_eq!(parse_clen_from_url(v6), Some(4_835_509));
		assert_eq!(detect_ip_family(v6), IpFamily::V6);

		let v4 = "https://rr3.googlevideo.com/videoplayback?ip=203.0.113.10&itag=250";
		assert_eq!(detect_ip_family(v4), IpFamily::V4);
		assert_eq!(parse_clen_from_url("https://example.com/audio"), None);
		assert_eq!(detect_ip_family("https://example.com/audio"), IpFamily::Any);
	}

	#[test]
	fn search_scorer_picks_exact_track_over_wrong_live_concert() {
		let cands = vec![
			SearchCandidate {
				id: "aaaaaaaaaaa".into(),
				title: "Steve Reich - Music for 18 Musicians (Live Concert)".into(),
				channel: "Concert Hall".into(),
				uploader: "Concert Hall".into(),
				dur: 3600.0,
			},
			SearchCandidate {
				id: "bbbbbbbbbbb".into(),
				title: "Four Organs".into(),
				channel: "Steve Reich - Topic".into(),
				uploader: "Steve Reich - Topic".into(),
				dur: 953.0,
			},
			SearchCandidate {
				id: "ccccccccccc".into(),
				title: "Steve Reich Four Organs Live Cover".into(),
				channel: "Random Channel".into(),
				uploader: "Random Channel".into(),
				dur: 1050.0,
			},
		];
		assert_eq!(
			pick_best_search_candidate(&cands, "Steve Reich", "Four Organs", Some(955)).as_deref(),
			Some("bbbbbbbbbbb")
		);
	}
}
