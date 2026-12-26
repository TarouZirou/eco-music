//! 単一動画の音声ストリームURL・メタデータを `yt-dlp` で解決する（単発プロセス・常駐なし）。

use crate::urls;
use serde::Deserialize;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct ResolvedTrack {
	pub id: [u8; 11],
	pub title: String,
	pub stream_url: String,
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
}

/// 動画IDから音声ストリームURL（WebM/Opus優先）を解決する。
pub fn resolve_track(id: [u8; 11], cancel: &AtomicBool) -> Result<ResolvedTrack, &'static str> {
	let id_str = std::str::from_utf8(&id).map_err(|_| "不正な動画IDです")?;
	if !urls::is_track_id(id_str) {
		return Err("不正な動画IDです");
	}
	if cancel.load(Ordering::Relaxed) {
		return Err("キャンセルされました");
	}
	let watch_url = format!("https://www.youtube.com/watch?v={id_str}");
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
			&watch_url,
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
		return Err("この曲を再生できません。次の曲へ進みます。yt-dlpの更新も確認してください。");
	}
	let first_line = raw.split(|&b| b == b'\n').next().unwrap_or(&raw);
	let parsed: YtdlpTrackJson = serde_json::from_slice(first_line)
		.map_err(|_| "音声メタデータの解析に失敗しました。yt-dlpの更新を確認してください。")?;
	let stream_url = parsed
		.url
		.filter(|u| u.starts_with("https://"))
		.ok_or("安全な音声URLを取得できません")?;
	let is_webm_opus = parsed.ext.as_deref() == Some("webm")
		&& parsed
			.acodec
			.as_deref()
			.is_some_and(|c| c.contains("opus"));
	let content_length = parsed
		.filesize
		.or_else(|| parse_clen_from_url(&stream_url))
		.or(parsed.filesize_approx);
	Ok(ResolvedTrack {
		id,
		title: parsed.title.unwrap_or_else(|| id_str.to_owned()),
		stream_url,
		is_webm_opus,
		duration_secs: parsed.duration.filter(|d| d.is_finite() && *d > 0.0),
		content_length,
	})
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
	fn extracts_clen_from_googlevideo_url() {
		let u = "https://rr3.googlevideo.com/videoplayback?itag=250&clen=4835509&dur=556.3";
		assert_eq!(parse_clen_from_url(u), Some(4_835_509));
		assert_eq!(parse_clen_from_url("https://example.com/audio"), None);
	}
}
