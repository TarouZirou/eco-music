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
		TrackSource::SearchQuery(query) => {
			let target = format!("ytsearch1:{query}");
			resolve_via_ytdlp(
				track.key(),
				&target,
				track.title.as_ref(),
				track.thumbnail_url(),
				cancel,
			)
		}
	}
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
}
