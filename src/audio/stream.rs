//! HTTP/1.1 Range チャンクによる有界リングバッファ音声ストリーマー。
//!
//! 1回あたり 512 KiB（Opus 70〜128kbps で約 30〜60 秒分）を単発 `curl --http1.1 -r` で取得し、
//! 完了次第 `curl` を即終了させるため、再生中の常駐 HTTP/TLS メモリは 0 B になる。
//! YouTube URL の IP 署名（IPv4/IPv6）に合わせて `-4`/`-6` と `User-Agent` を付与して 403 を防ぐ。

use super::resolver::IpFamily;
use std::collections::VecDeque;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const CHUNK_BYTES: u64 = 512 * 1024;
/// バッファ上限（1.5 MiB = 128kbps で約96秒、70kbps で約175秒の先読み）。
const MAX_BUFFER_BYTES: usize = 3 * 512 * 1024;
/// この残量を下回ったら次チャンクを先行取得する（512 KiB ≒ 30〜60秒の余裕）。
const LOW_WATER_BYTES: usize = 512 * 1024;
const CHUNK_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RETRIES: u32 = 3;

struct SharedBuffer {
	bytes: VecDeque<u8>,
	eof: bool,
	error: bool,
	buffering: bool,
}

pub struct ChunkedHttpsStream {
	shared: Arc<(Mutex<SharedBuffer>, Condvar)>,
	cancel: Arc<AtomicBool>,
	worker: Option<std::thread::JoinHandle<()>>,
	on_buffering: Option<Box<dyn Fn(bool) + Send>>,
	was_buffering: bool,
}

impl ChunkedHttpsStream {
	pub fn start(
		url: String,
		user_agent: Option<String>,
		ip_family: IpFamily,
		content_length: Option<u64>,
		cancel: Arc<AtomicBool>,
		on_buffering: Option<Box<dyn Fn(bool) + Send>>,
	) -> Self {
		Self::start_with_prefix(
			url,
			user_agent,
			ip_family,
			content_length,
			Vec::new(),
			false,
			cancel,
			on_buffering,
		)
	}

	/// 既にプリロード済みの先頭チャンク（最大 512 KiB）を初期投入して 0ms で再生開始する。
	#[allow(clippy::too_many_arguments)]
	pub fn start_with_prefix(
		url: String,
		user_agent: Option<String>,
		ip_family: IpFamily,
		content_length: Option<u64>,
		prefix: Vec<u8>,
		prefix_eof: bool,
		cancel: Arc<AtomicBool>,
		on_buffering: Option<Box<dyn Fn(bool) + Send>>,
	) -> Self {
		let initial_offset = prefix.len() as u64;
		Self::start_inner(
			url,
			user_agent,
			ip_family,
			content_length,
			prefix,
			initial_offset,
			prefix_eof,
			cancel,
			on_buffering,
		)
	}

	/// 任意のバイトオフセットから HTTP Range 取得を開始する（シーク用）。
	#[allow(clippy::too_many_arguments)]
	pub fn start_at_offset(
		url: String,
		user_agent: Option<String>,
		ip_family: IpFamily,
		content_length: Option<u64>,
		start_offset: u64,
		cancel: Arc<AtomicBool>,
		on_buffering: Option<Box<dyn Fn(bool) + Send>>,
	) -> Self {
		Self::start_inner(
			url,
			user_agent,
			ip_family,
			content_length,
			Vec::new(),
			start_offset,
			false,
			cancel,
			on_buffering,
		)
	}

	#[allow(clippy::too_many_arguments)]
	fn start_inner(
		url: String,
		user_agent: Option<String>,
		ip_family: IpFamily,
		content_length: Option<u64>,
		prefix: Vec<u8>,
		initial_offset: u64,
		prefix_eof: bool,
		cancel: Arc<AtomicBool>,
		on_buffering: Option<Box<dyn Fn(bool) + Send>>,
	) -> Self {
		let already_eof =
			prefix_eof || content_length.is_some_and(|total| initial_offset >= total);
		let mut deque = VecDeque::with_capacity(prefix.len().max(512 * 1024));
		deque.extend(prefix);
		let shared = Arc::new((
			Mutex::new(SharedBuffer {
				bytes: deque,
				eof: already_eof,
				error: false,
				buffering: false,
			}),
			Condvar::new(),
		));
		let worker = if already_eof {
			None
		} else {
			let shared_w = Arc::clone(&shared);
			let cancel_w = Arc::clone(&cancel);
			Some(std::thread::spawn(move || {
				fetch_loop(
					&url,
					user_agent.as_deref(),
					ip_family,
					content_length,
					initial_offset,
					&shared_w,
					&cancel_w,
				);
			}))
		};
		Self {
			shared,
			cancel,
			worker,
			on_buffering,
			was_buffering: false,
		}
	}

	pub fn wake_cancel(&self) {
		self.cancel.store(true, Ordering::SeqCst);
		self.shared.1.notify_all();
	}
}

/// 次曲の 0ms 再生切替用: 先頭 1 チャンク（最大 512 KiB ≒ 30〜60 秒分）を事前取得する。
pub fn fetch_initial_chunk(
	url: &str,
	user_agent: Option<&str>,
	ip_family: IpFamily,
	content_length: Option<u64>,
	cancel: &AtomicBool,
) -> Option<(Vec<u8>, bool)> {
	if cancel.load(Ordering::Relaxed) || url.is_empty() {
		return None;
	}
	let end = match content_length {
		Some(total) if total > 0 => (CHUNK_BYTES - 1).min(total - 1),
		_ => CHUNK_BYTES - 1,
	};
	let expected_len = end + 1;
	for attempt in 0..=1 {
		if cancel.load(Ordering::Relaxed) {
			return None;
		}
		match fetch_range_chunk(url, user_agent, ip_family, 0, end, cancel) {
			Ok(data) if !data.is_empty() => {
				let received = data.len() as u64;
				let hit_eof =
					received < expected_len || content_length.is_some_and(|total| received >= total);
				return Some((data, hit_eof));
			}
			Ok(_) | Err(FetchErr::Cancelled) | Err(FetchErr::RangeEnd) => return None,
			Err(FetchErr::Transient) if attempt == 0 => {
				std::thread::sleep(Duration::from_millis(200));
			}
			Err(FetchErr::Transient) => return None,
		}
	}
	None
}

impl Read for ChunkedHttpsStream {
	fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
		if dst.is_empty() {
			return Ok(0);
		}
		let (lock, cv) = &*self.shared;
		let mut guard = lock.lock().unwrap();
		loop {
			if self.cancel.load(Ordering::Relaxed) {
				return Ok(0);
			}
			if !guard.bytes.is_empty() {
				if self.was_buffering {
					self.was_buffering = false;
					guard.buffering = false;
					if let Some(cb) = &self.on_buffering {
						cb(false);
					}
				}
				let mut copied = 0;
				while copied < dst.len() {
					let (front, _) = guard.bytes.as_slices();
					if front.is_empty() {
						break;
					}
					let n = front.len().min(dst.len() - copied);
					dst[copied..copied + n].copy_from_slice(&front[..n]);
					guard.bytes.drain(..n);
					copied += n;
				}
				if guard.bytes.len() <= LOW_WATER_BYTES {
					cv.notify_all();
				}
				return Ok(copied);
			}
			if guard.eof {
				return Ok(0);
			}
			if guard.error {
				return Err(io::Error::other("音声ストリームの通信エラー"));
			}
			if !self.was_buffering {
				self.was_buffering = true;
				guard.buffering = true;
				if let Some(cb) = &self.on_buffering {
					cb(true);
				}
			}
			let (g, _) = cv
				.wait_timeout(guard, Duration::from_millis(100))
				.unwrap();
			guard = g;
		}
	}
}

impl Drop for ChunkedHttpsStream {
	fn drop(&mut self) {
		self.wake_cancel();
		if let Some(worker) = self.worker.take() {
			let _ = worker.join();
		}
	}
}

fn fetch_loop(
	url: &str,
	user_agent: Option<&str>,
	ip_family: IpFamily,
	content_length: Option<u64>,
	initial_offset: u64,
	shared: &(Mutex<SharedBuffer>, Condvar),
	cancel: &AtomicBool,
) {
	let (lock, cv) = shared;
	let mut offset = initial_offset;
	loop {
		if cancel.load(Ordering::Relaxed) {
			break;
		}
		if let Some(total) = content_length
			&& offset >= total
		{
			let mut g = lock.lock().unwrap();
			g.eof = true;
			cv.notify_all();
			break;
		}
		// バッファに十分な先読みがある間は curl を起動せずスリープ（0% CPU / 0 B HTTP RAM）
		{
			let mut g = lock.lock().unwrap();
			while !cancel.load(Ordering::Relaxed) && g.bytes.len() > LOW_WATER_BYTES {
				let (next_g, _) = cv.wait_timeout(g, Duration::from_millis(200)).unwrap();
				g = next_g;
			}
			if cancel.load(Ordering::Relaxed) {
				break;
			}
			if g.bytes.len() >= MAX_BUFFER_BYTES {
				continue;
			}
		}

		let end = match content_length {
			Some(total) => (offset + CHUNK_BYTES - 1).min(total.saturating_sub(1)),
			None => offset + CHUNK_BYTES - 1,
		};
		let expected_len = end - offset + 1;

		let mut chunk = None;
		for attempt in 0..=MAX_RETRIES {
			if cancel.load(Ordering::Relaxed) {
				break;
			}
			match fetch_range_chunk(url, user_agent, ip_family, offset, end, cancel) {
				Ok(data) => {
					chunk = Some(data);
					break;
				}
				Err(FetchErr::Cancelled) => break,
				Err(FetchErr::RangeEnd) => {
					chunk = Some(Vec::new());
					break;
				}
				Err(FetchErr::Transient) if attempt < MAX_RETRIES => {
					let wait = Duration::from_secs(1 << attempt);
					let deadline = Instant::now() + wait;
					while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
						std::thread::sleep(Duration::from_millis(50));
					}
				}
				Err(FetchErr::Transient) => break,
			}
		}

		match chunk {
			Some(data) if data.is_empty() => {
				let mut g = lock.lock().unwrap();
				g.eof = true;
				cv.notify_all();
				break;
			}
			Some(data) => {
				let received = data.len() as u64;
				offset += received;
				let hit_eof =
					received < expected_len || content_length.is_some_and(|total| offset >= total);
				let mut g = lock.lock().unwrap();
				g.bytes.extend(data);
				if hit_eof {
					g.eof = true;
				}
				cv.notify_all();
				if hit_eof {
					break;
				}
			}
			None => {
				if !cancel.load(Ordering::Relaxed) {
					let mut g = lock.lock().unwrap();
					g.error = true;
					cv.notify_all();
				}
				break;
			}
		}
	}
}

enum FetchErr {
	Cancelled,
	RangeEnd,
	Transient,
}

fn fetch_range_chunk(
	url: &str,
	user_agent: Option<&str>,
	ip_family: IpFamily,
	start: u64,
	end: u64,
	cancel: &AtomicBool,
) -> Result<Vec<u8>, FetchErr> {
	let range = format!("{start}-{end}");
	let max_len = (end.saturating_sub(start) + 1) as usize;
	let mut cmd = Command::new("curl");
	cmd.args([
		"-sS",
		"-L",
		"--fail",
		"--proto",
		"=https",
		"--http1.1",
		"--max-time",
		"15",
	]);
	match ip_family {
		IpFamily::V6 => {
			cmd.arg("-6");
		}
		IpFamily::V4 => {
			cmd.arg("-4");
		}
		IpFamily::Any => {}
	}
	if let Some(ua) = user_agent.filter(|s| !s.is_empty()) {
		cmd.args(["-A", ua]);
	}
	cmd
		.args(["-r", &range, "--", url])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.process_group(0);

	let mut child = cmd.spawn().map_err(|_| FetchErr::Transient)?;
	let stdout = child.stdout.take().ok_or(FetchErr::Transient)?;
	let stderr = child.stderr.take().ok_or(FetchErr::Transient)?;

	let out_reader = std::thread::spawn(move || {
		let mut buf = Vec::with_capacity(max_len.min(512 * 1024));
		let _ = stdout.take(max_len as u64).read_to_end(&mut buf);
		buf
	});
	let err_reader = std::thread::spawn(move || {
		let mut buf = Vec::with_capacity(256);
		let _ = stderr.take(512).read_to_end(&mut buf);
		buf
	});

	let deadline = Instant::now() + CHUNK_TIMEOUT;
	let pid = child.id() as libc::pid_t;
	let status = loop {
		if cancel.load(Ordering::Relaxed) {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = out_reader.join();
			let _ = err_reader.join();
			return Err(FetchErr::Cancelled);
		}
		match child.try_wait() {
			Ok(Some(st)) if out_reader.is_finished() && err_reader.is_finished() => break st,
			Ok(Some(_)) | Ok(None) => {}
			Err(_) => {
				unsafe {
					libc::kill(-pid, libc::SIGKILL);
				}
				let _ = child.wait();
				let _ = out_reader.join();
				let _ = err_reader.join();
				return Err(FetchErr::Transient);
			}
		}
		if Instant::now() >= deadline {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = out_reader.join();
			let _ = err_reader.join();
			return Err(FetchErr::Transient);
		}
		std::thread::sleep(Duration::from_millis(15));
	};

	let data = out_reader.join().unwrap_or_default();
	let err_bytes = err_reader.join().unwrap_or_default();
	if status.success() {
		Ok(data)
	} else {
		let err_str = String::from_utf8_lossy(&err_bytes);
		if err_str.contains("416") {
			Err(FetchErr::RangeEnd)
		} else {
			Err(FetchErr::Transient)
		}
	}
}
