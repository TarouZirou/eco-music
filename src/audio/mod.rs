//! インプロセス超省メモリ音声再生エンジン（WebM + `libopus` + ALSA/PulseAudio）。
//!
//! 外部 `mpv` プロセス（約 70 MiB RSS）を使わずに YouTube の WebM/Opus 音声を直接再生する。
//! - 1.5 MiB の有界リングバッファへ 512 KiB チャンク単位で先行取得（常駐 HTTP/TLS 0 B）。
//! - 次曲の URL を再生中に自動プリフェッチ。
//! - 再生位置イベントは整数秒単位（1Hz）で通知し、一時停止・停止時は CPU 0.0%。

pub mod opus;
pub mod output;
pub mod resolver;
pub mod stream;
pub mod webm;

use crate::EcoEvent;
use crate::extract::Track;
use crate::player;
use opus::{MAX_FRAME_SAMPLES, OPUS_CHANNELS, OpusDecoder};
use output::AudioSink;
use resolver::ResolvedTrack;
use serde_json::json;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use stream::ChunkedHttpsStream;
use webm::WebmDemuxer;

/// 音量係数（旧 `--volume=70` 相当: 0.70）。
const VOLUME_SCALE: f32 = 0.70;

pub enum AudioCommand {
	LoadQueue { tracks: Vec<Track>, repeat: bool },
	Next,
	Prev,
	SetRepeat(bool),
	Stop,
	Quit,
}

/// インプロセス再生エンジンを利用できるか（`yt-dlp`, `curl`, `libopus` が揃っているか）。
pub fn native_available() -> bool {
	player::find_executable("yt-dlp").is_some()
		&& player::find_executable("curl").is_some()
		&& opus::is_available()
}

pub struct AudioEngine {
	cmd_tx: Option<Sender<AudioCommand>>,
	track_cancel: Arc<AtomicBool>,
	prefetch_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
	pause_state: Arc<(Mutex<bool>, Condvar)>,
	worker: Option<std::thread::JoinHandle<()>>,
}

impl AudioEngine {
	pub fn start(events: Sender<EcoEvent>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
		let (tx, rx) = mpsc::channel::<AudioCommand>();
		let track_cancel = Arc::new(AtomicBool::new(false));
		let prefetch_cancel = Arc::new(Mutex::new(None));
		let pause_state = Arc::new((Mutex::new(false), Condvar::new()));
		let tc = Arc::clone(&track_cancel);
		let pfc = Arc::clone(&prefetch_cancel);
		let ps = Arc::clone(&pause_state);
		let worker = std::thread::spawn(move || {
			engine_loop(rx, events, wake, tc, pfc, ps);
		});
		Self {
			cmd_tx: Some(tx),
			track_cancel,
			prefetch_cancel,
			pause_state,
			worker: Some(worker),
		}
	}

	pub fn load_queue(&self, tracks: Vec<Track>, repeat: bool) {
		self.cancel_prefetch();
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::LoadQueue { tracks, repeat });
		}
	}

	pub fn toggle_pause(&self) {
		let (lock, cv) = &*self.pause_state;
		let mut paused = lock.lock().unwrap();
		*paused = !*paused;
		cv.notify_all();
	}

	pub fn next(&self) {
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::Next);
		}
	}

	pub fn prev(&self) {
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::Prev);
		}
	}

	pub fn set_repeat(&self, repeat: bool) {
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::SetRepeat(repeat));
		}
	}

	pub fn stop(&self) {
		self.cancel_prefetch();
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::Stop);
		}
	}

	pub fn close(&mut self) {
		self.cancel_prefetch();
		self.interrupt_current();
		if let Some(tx) = self.cmd_tx.take() {
			let _ = tx.send(AudioCommand::Quit);
		}
		if let Some(worker) = self.worker.take() {
			let _ = worker.join();
		}
	}

	fn cancel_prefetch(&self) {
		if let Some(cancel) = self.prefetch_cancel.lock().unwrap().as_ref() {
			cancel.store(true, Ordering::SeqCst);
		}
	}

	fn interrupt_current(&self) {
		self.track_cancel.store(true, Ordering::SeqCst);
		let (lock, cv) = &*self.pause_state;
		*lock.lock().unwrap() = false;
		cv.notify_all();
	}
}

impl Drop for AudioEngine {
	fn drop(&mut self) {
		self.close();
	}
}

fn emit_mpv_prop(events: &Sender<EcoEvent>, wake: &dyn Fn(), name: &str, data: serde_json::Value) {
	let ev = json!({
		"event": "property-change",
		"name": name,
		"data": data,
	});
	if events.send(EcoEvent::Mpv(ev)).is_ok() {
		wake();
	}
}

fn emit_mpv_event(events: &Sender<EcoEvent>, wake: &dyn Fn(), value: serde_json::Value) {
	if events.send(EcoEvent::Mpv(value)).is_ok() {
		wake();
	}
}

struct PrefetchState {
	id: [u8; 11],
	cancel: Arc<AtomicBool>,
	handle: std::thread::JoinHandle<Result<ResolvedTrack, &'static str>>,
}

fn engine_loop(
	rx: Receiver<AudioCommand>,
	events: Sender<EcoEvent>,
	wake: Arc<dyn Fn() + Send + Sync>,
	track_cancel: Arc<AtomicBool>,
	prefetch_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
	pause_state: Arc<(Mutex<bool>, Condvar)>,
) {
	let mut queue: Vec<Track> = Vec::new();
	let mut index: usize = 0;
	let mut repeat = false;
	let mut playing = false;
	let mut prefetch: Option<PrefetchState> = None;

	loop {
		// キューが空または停止中は完全スリープ（0.0% CPU）
		if !playing || queue.is_empty() {
			match rx.recv() {
				Ok(cmd) => {
					if !apply_command(
						cmd,
						&mut queue,
						&mut index,
						&mut repeat,
						&mut playing,
						&mut prefetch,
						&events,
						wake.as_ref(),
						&pause_state,
					) {
						break;
					}
				}
				Err(_) => break,
			}
			continue;
		}

		// 保留コマンドがあれば先にすべて処理する
		let mut quit = false;
		while let Ok(cmd) = rx.try_recv() {
			if !apply_command(
				cmd,
				&mut queue,
				&mut index,
				&mut repeat,
				&mut playing,
				&mut prefetch,
				&events,
				wake.as_ref(),
				&pause_state,
			) {
				quit = true;
				break;
			}
		}
		if quit {
			break;
		}
		if !playing || queue.is_empty() {
			continue;
		}
		if index >= queue.len() {
			if repeat {
				index = 0;
			} else {
				playing = false;
				emit_mpv_event(&events, wake.as_ref(), json!({"event": "idle"}));
				crate::trim_heap();
				continue;
			}
		}

		track_cancel.store(false, Ordering::SeqCst);
		let current_track = queue[index].clone();
		emit_mpv_prop(
			&events,
			wake.as_ref(),
			"media-title",
			json!(&*current_track.title),
		);
		emit_mpv_prop(&events, wake.as_ref(), "path", json!(current_track.url()));
		emit_mpv_prop(&events, wake.as_ref(), "time-pos", json!(0.0));
		emit_mpv_prop(&events, wake.as_ref(), "duration", json!(0.0));

		// 先行解決済みの次曲キャッシュがあれば再利用する
		*prefetch_cancel.lock().unwrap() = None;
		let resolved = match prefetch.take() {
			Some(pf) if pf.id == current_track.id => {
				while !pf.handle.is_finished() {
					if track_cancel.load(Ordering::Relaxed) {
						pf.cancel.store(true, Ordering::SeqCst);
						break;
					}
					std::thread::sleep(Duration::from_millis(25));
				}
				if track_cancel.load(Ordering::Relaxed) {
					let _ = pf.handle.join();
					Err("キャンセルされました")
				} else {
					match pf.handle.join() {
						Ok(res) => res,
						Err(_) => resolver::resolve_track(current_track.id, &track_cancel),
					}
				}
			}
			Some(pf) => {
				pf.cancel.store(true, Ordering::SeqCst);
				let _ = pf.handle.join();
				resolver::resolve_track(current_track.id, &track_cancel)
			}
			None => resolver::resolve_track(current_track.id, &track_cancel),
		};

		let resolved = match resolved {
			Ok(r) => r,
			Err(_) if track_cancel.load(Ordering::Relaxed) => continue,
			Err(_) => {
				emit_mpv_event(
					&events,
					wake.as_ref(),
					json!({"event": "end-file", "reason": "error"}),
				);
				index += 1;
				continue;
			}
		};

		if !resolved.title.is_empty() {
			emit_mpv_prop(&events, wake.as_ref(), "media-title", json!(&resolved.title));
		}
		if let Some(dur) = resolved.duration_secs {
			emit_mpv_prop(&events, wake.as_ref(), "duration", json!(dur));
		}

		// 次曲があれば再生開始と同時にバックグラウンドで先行解決する
		let next_idx = if index + 1 < queue.len() {
			Some(index + 1)
		} else if repeat && queue.len() > 1 {
			Some(0)
		} else {
			None
		};
		if let Some(ni) = next_idx {
			let next_id = queue[ni].id;
			let pf_cancel = Arc::new(AtomicBool::new(false));
			*prefetch_cancel.lock().unwrap() = Some(Arc::clone(&pf_cancel));
			let pf_cancel_w = Arc::clone(&pf_cancel);
			let handle = std::thread::spawn(move || resolver::resolve_track(next_id, &pf_cancel_w));
			prefetch = Some(PrefetchState {
				id: next_id,
				cancel: pf_cancel,
				handle,
			});
		}

		let outcome = if resolved.is_webm_opus {
			play_webm_opus(&resolved, &events, &wake, &track_cancel, &pause_state)
		} else {
			play_ffmpeg_pcm(&resolved, &events, &wake, &track_cancel, &pause_state)
		};

		match outcome {
			PlayOutcome::Finished => {
				index += 1;
			}
			PlayOutcome::Error => {
				emit_mpv_event(
					&events,
					wake.as_ref(),
					json!({"event": "end-file", "reason": "error"}),
				);
				index += 1;
			}
			PlayOutcome::Interrupted => {
				// 次のループ先頭でコマンド（Next/Prev/Stop/LoadQueue/Quit）を処理する
			}
		}
		crate::trim_heap();
	}

	*prefetch_cancel.lock().unwrap() = None;
	if let Some(pf) = prefetch.take() {
		pf.cancel.store(true, Ordering::SeqCst);
		let _ = pf.handle.join();
	}
}

#[allow(clippy::too_many_arguments)]
fn apply_command(
	cmd: AudioCommand,
	queue: &mut Vec<Track>,
	index: &mut usize,
	repeat: &mut bool,
	playing: &mut bool,
	prefetch: &mut Option<PrefetchState>,
	events: &Sender<EcoEvent>,
	wake: &dyn Fn(),
	pause_state: &(Mutex<bool>, Condvar),
) -> bool {
	match cmd {
		AudioCommand::LoadQueue { tracks, repeat: r } => {
			if let Some(pf) = prefetch.take() {
				pf.cancel.store(true, Ordering::SeqCst);
				let _ = pf.handle.join();
			}
			*queue = tracks;
			*index = 0;
			*repeat = r;
			*playing = !queue.is_empty();
			*pause_state.0.lock().unwrap() = false;
			true
		}
		AudioCommand::Next => {
			if !queue.is_empty() {
				if *index + 1 < queue.len() {
					*index += 1;
				} else if *repeat {
					*index = 0;
				} else {
					*playing = false;
					emit_mpv_event(events, wake, json!({"event": "idle"}));
					crate::trim_heap();
				}
			}
			true
		}
		AudioCommand::Prev => {
			if !queue.is_empty() {
				if *index > 0 {
					*index -= 1;
				} else if *repeat {
					*index = queue.len() - 1;
				}
			}
			true
		}
		AudioCommand::SetRepeat(r) => {
			*repeat = r;
			true
		}
		AudioCommand::Stop => {
			if let Some(pf) = prefetch.take() {
				pf.cancel.store(true, Ordering::SeqCst);
				let _ = pf.handle.join();
			}
			queue.clear();
			queue.shrink_to_fit();
			*index = 0;
			*playing = false;
			*pause_state.0.lock().unwrap() = false;
			emit_mpv_event(events, wake, json!({"event": "idle"}));
			crate::trim_heap();
			true
		}
		AudioCommand::Quit => false,
	}
}

enum PlayOutcome {
	Finished,
	Interrupted,
	Error,
}

fn play_webm_opus(
	track: &ResolvedTrack,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
) -> PlayOutcome {
	let Some(mut decoder) = OpusDecoder::new() else {
		return PlayOutcome::Error;
	};
	let Some(mut sink) = AudioSink::open() else {
		return PlayOutcome::Error;
	};

	let ev_cb = events.clone();
	let wake_cb = Arc::clone(wake);
	let stream = ChunkedHttpsStream::start(
		track.stream_url.clone(),
		track.user_agent.clone(),
		track.ip_family,
		track.content_length,
		Arc::clone(cancel),
		Some(Box::new(move |buffering| {
			emit_mpv_prop(&ev_cb, wake_cb.as_ref(), "paused-for-cache", json!(buffering));
		})),
	);
	let mut demux = WebmDemuxer::new(stream);
	let mut pcm = vec![0i16; MAX_FRAME_SAMPLES * OPUS_CHANNELS as usize];
	let mut started = false;
	let mut last_sec: Option<u64> = None;
	let mut duration_reported = track.duration_secs.is_some();

	loop {
		if cancel.load(Ordering::Relaxed) {
			return PlayOutcome::Interrupted;
		}
		// 一時停止中はデバイスバッファを解放し、Condvarで完全スリープ（0.0% CPU）
		{
			let (lock, cv) = &**pause_state;
			let mut paused = lock.lock().unwrap();
			if *paused {
				sink.drop_buffered();
				emit_mpv_prop(events, wake.as_ref(), "pause", json!(true));
				while *paused && !cancel.load(Ordering::Relaxed) {
					paused = cv.wait(paused).unwrap();
				}
				if cancel.load(Ordering::Relaxed) {
					return PlayOutcome::Interrupted;
				}
				emit_mpv_prop(events, wake.as_ref(), "pause", json!(false));
			}
		}

		match demux.next_frame() {
			Ok(Some(frame)) => {
				if !duration_reported
					&& let Some(dur) = demux.duration_secs
				{
					duration_reported = true;
					emit_mpv_prop(events, wake.as_ref(), "duration", json!(dur));
				}
				let Some(samples) = decoder.decode(&frame.data, &mut pcm) else {
					continue;
				};
				if !started {
					started = true;
					emit_mpv_event(events, wake.as_ref(), json!({"event": "file-loaded"}));
				}
				// 音量調整（インプレース、追加メモリ0）
				let total_samples = samples * OPUS_CHANNELS as usize;
				for s in &mut pcm[..total_samples] {
					*s = (*s as f32 * VOLUME_SCALE) as i16;
				}
				if !sink.write_frames(&pcm[..total_samples], samples) {
					return PlayOutcome::Error;
				}
				let sec = frame.timestamp_secs.max(0.0) as u64;
				if last_sec != Some(sec) {
					last_sec = Some(sec);
					emit_mpv_prop(events, wake.as_ref(), "time-pos", json!(sec as f64));
				}
			}
			Ok(None) => {
				return if cancel.load(Ordering::Relaxed) {
					PlayOutcome::Interrupted
				} else if started {
					sink.drain();
					PlayOutcome::Finished
				} else {
					PlayOutcome::Error
				};
			}
			Err(_) => {
				return if cancel.load(Ordering::Relaxed) {
					PlayOutcome::Interrupted
				} else {
					PlayOutcome::Error
				};
			}
		}
	}
}

/// WebM/Opus 以外の稀な音声形式（M4A/AAC 等）向けの単発 `ffmpeg` PCM フォールバック。
fn play_ffmpeg_pcm(
	track: &ResolvedTrack,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
) -> PlayOutcome {
	if player::find_executable("ffmpeg").is_none() {
		return PlayOutcome::Error;
	}
	let Some(mut sink) = AudioSink::open() else {
		return PlayOutcome::Error;
	};
	let mut cmd = Command::new("ffmpeg");
	cmd
		.args([
			"-v", "error", "-nostdin", "-i", "pipe:0", "-vn", "-f", "s16le", "-ac", "2", "-ar",
			"48000", "pipe:1",
		])
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);
	let Ok(mut child) = cmd.spawn() else {
		return PlayOutcome::Error;
	};
	let pid = child.id() as libc::pid_t;
	let Some(mut stdin) = child.stdin.take() else {
		unsafe {
			libc::kill(-pid, libc::SIGKILL);
		}
		let _ = child.wait();
		return PlayOutcome::Error;
	};
	let Some(mut stdout) = child.stdout.take() else {
		unsafe {
			libc::kill(-pid, libc::SIGKILL);
		}
		let _ = child.wait();
		return PlayOutcome::Error;
	};

	let ev_cb = events.clone();
	let wake_cb = Arc::clone(wake);
	let feeder_cancel = Arc::new(AtomicBool::new(false));
	let mut stream = ChunkedHttpsStream::start(
		track.stream_url.clone(),
		track.user_agent.clone(),
		track.ip_family,
		track.content_length,
		Arc::clone(&feeder_cancel),
		Some(Box::new(move |buffering| {
			emit_mpv_prop(&ev_cb, wake_cb.as_ref(), "paused-for-cache", json!(buffering));
		})),
	);
	let parent_cancel = Arc::clone(cancel);
	let fc_w = Arc::clone(&feeder_cancel);
	let feeder = std::thread::spawn(move || {
		let mut buf = [0u8; 16 * 1024];
		while !parent_cancel.load(Ordering::Relaxed) && !fc_w.load(Ordering::Relaxed) {
			match stream.read(&mut buf) {
				Ok(0) | Err(_) => break,
				Ok(n) => {
					if stdin.write_all(&buf[..n]).is_err() {
						break;
					}
				}
			}
		}
		drop(stdin);
		drop(stream);
	});

	// 20ms = 960 frames * 2ch * 2bytes = 3840 bytes
	let mut raw = [0u8; 3840];
	let mut pcm = [0i16; 960 * 2];
	let mut started = false;
	let mut total_frames: u64 = 0;
	let mut last_sec: Option<u64> = None;
	let mut outcome = PlayOutcome::Finished;

	loop {
		if cancel.load(Ordering::Relaxed) {
			outcome = PlayOutcome::Interrupted;
			break;
		}
		{
			let (lock, cv) = &**pause_state;
			let mut paused = lock.lock().unwrap();
			if *paused {
				sink.drop_buffered();
				emit_mpv_prop(events, wake.as_ref(), "pause", json!(true));
				while *paused && !cancel.load(Ordering::Relaxed) {
					paused = cv.wait(paused).unwrap();
				}
				if cancel.load(Ordering::Relaxed) {
					outcome = PlayOutcome::Interrupted;
					break;
				}
				emit_mpv_prop(events, wake.as_ref(), "pause", json!(false));
			}
		}
		let mut filled = 0;
		while filled < raw.len() {
			match stdout.read(&mut raw[filled..]) {
				Ok(0) => break,
				Ok(n) => filled += n,
				Err(_) => {
					filled = 0;
					outcome = PlayOutcome::Error;
					break;
				}
			}
		}
		let frames = filled / 4;
		if frames == 0 {
			if !started && !matches!(outcome, PlayOutcome::Interrupted) {
				outcome = PlayOutcome::Error;
			}
			break;
		}
		for i in 0..frames * 2 {
			let s = i16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
			pcm[i] = (s as f32 * VOLUME_SCALE) as i16;
		}
		if !started {
			started = true;
			emit_mpv_event(events, wake.as_ref(), json!({"event": "file-loaded"}));
		}
		if !sink.write_frames(&pcm[..frames * 2], frames) {
			outcome = PlayOutcome::Error;
			break;
		}
		total_frames += frames as u64;
		let sec = total_frames / 48_000;
		if last_sec != Some(sec) {
			last_sec = Some(sec);
			emit_mpv_prop(events, wake.as_ref(), "time-pos", json!(sec as f64));
		}
	}

	feeder_cancel.store(true, Ordering::SeqCst);
	unsafe {
		libc::kill(-pid, libc::SIGKILL);
	}
	drop(stdout);
	let _ = child.wait();
	let _ = feeder.join();

	if cancel.load(Ordering::Relaxed) {
		PlayOutcome::Interrupted
	} else {
		if matches!(outcome, PlayOutcome::Finished) && started {
			sink.drain();
		}
		outcome
	}
}
