//! インプロセス超省メモリ音声再生エンジン（WebM/Opus + ローカル/非Opus `ffmpeg` + PipeWire-Pulse/ALSA）。
//!
//! - 1.5 MiB の有界リングバッファへ 512 KiB チャンク単位で先行取得（常駐 HTTP/TLS 0 B）。
//! - 次曲の URL 解決だけでなく**先頭 512 KiB（約 30〜60 秒分の音声データ）までバックグラウンドでプリロード**し、
//!   連続再生・次曲送り時の読み込み待ち時間を 0 秒にする。
//! - 連続再生中は `AudioSink` を再利用し、音量は 20ms フレーム単位でリアルタイム反映する。
//! - 3 段階リピート（`Off` / `All` / `One`）対応。

pub mod opus;
pub mod output;
pub mod resolver;
pub mod stream;
pub mod webm;

use crate::EcoEvent;
use crate::extract::Track;
use crate::player;
use crate::settings::RepeatMode;
use opus::{MAX_FRAME_SAMPLES, OPUS_CHANNELS, OpusDecoder};
use output::AudioSink;
use resolver::ResolvedTrack;
use serde_json::json;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use stream::ChunkedHttpsStream;
use webm::WebmDemuxer;

pub enum AudioCommand {
	LoadQueue {
		tracks: Vec<Track>,
		start_index: usize,
		repeat: RepeatMode,
	},
	Seek(f64),
	Next,
	Prev,
	SetRepeat(RepeatMode),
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
	volume: Arc<AtomicU32>,
	ab_loop: Arc<(AtomicU64, AtomicU64)>,
	worker: Option<std::thread::JoinHandle<()>>,
}

impl AudioEngine {
	pub fn start(
		events: Sender<EcoEvent>,
		wake: Arc<dyn Fn() + Send + Sync>,
		initial_volume: f32,
	) -> Self {
		let (tx, rx) = mpsc::channel::<AudioCommand>();
		let track_cancel = Arc::new(AtomicBool::new(false));
		let prefetch_cancel = Arc::new(Mutex::new(None));
		let pause_state = Arc::new((Mutex::new(false), Condvar::new()));
		let volume = Arc::new(AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()));
		let ab_loop = Arc::new((
			AtomicU64::new(f64::NAN.to_bits()),
			AtomicU64::new(f64::NAN.to_bits()),
		));
		let tc = Arc::clone(&track_cancel);
		let pfc = Arc::clone(&prefetch_cancel);
		let ps = Arc::clone(&pause_state);
		let vol = Arc::clone(&volume);
		let ab = Arc::clone(&ab_loop);
		let worker = std::thread::spawn(move || {
			engine_loop(rx, events, wake, tc, pfc, ps, vol, ab);
		});
		Self {
			cmd_tx: Some(tx),
			track_cancel,
			prefetch_cancel,
			pause_state,
			volume,
			ab_loop,
			worker: Some(worker),
		}
	}

	pub fn set_ab_loop(&self, range: Option<(f64, f64)>) {
		store_ab_loop(&self.ab_loop, range);
	}

	pub fn load_queue(&self, tracks: Vec<Track>, start_index: usize, repeat: RepeatMode) {
		self.cancel_prefetch();
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::LoadQueue {
				tracks,
				start_index,
				repeat,
			});
		}
	}

	pub fn seek(&self, target_secs: f64) {
		self.interrupt_current();
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(AudioCommand::Seek(target_secs.max(0.0)));
		}
	}

	pub fn set_volume(&self, volume: f32) {
		self.volume
			.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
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

	pub fn set_repeat(&self, repeat: RepeatMode) {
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

#[inline]
fn load_volume(vol: &AtomicU32) -> f32 {
	f32::from_bits(vol.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

#[inline]
fn store_ab_loop(ab: &(AtomicU64, AtomicU64), range: Option<(f64, f64)>) {
	match range {
		Some((a, b)) if a.is_finite() && b.is_finite() && b > a + 0.2 => {
			ab.0.store(a.max(0.0).to_bits(), Ordering::Relaxed);
			ab.1.store(b.to_bits(), Ordering::Relaxed);
		}
		_ => {
			ab.0.store(f64::NAN.to_bits(), Ordering::Relaxed);
			ab.1.store(f64::NAN.to_bits(), Ordering::Relaxed);
		}
	}
}

#[inline]
fn load_ab_loop(ab: &(AtomicU64, AtomicU64)) -> Option<(f64, f64)> {
	let a = f64::from_bits(ab.0.load(Ordering::Relaxed));
	let b = f64::from_bits(ab.1.load(Ordering::Relaxed));
	(a.is_finite() && b.is_finite() && b > a + 0.2).then_some((a.max(0.0), b))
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

struct PreloadedTrack {
	resolved: ResolvedTrack,
	initial_chunk: Vec<u8>,
	initial_eof: bool,
}

struct PrefetchState {
	key: String,
	cancel: Arc<AtomicBool>,
	handle: std::thread::JoinHandle<Result<PreloadedTrack, &'static str>>,
}

/// トラックの URL 解決＋先頭 512 KiB 音声チャンクのプリロードを一括実行する。
fn resolve_and_preload(
	track: &Track,
	cancel: &AtomicBool,
) -> Result<PreloadedTrack, &'static str> {
	let resolved = resolver::resolve_track_source(track, cancel)?;
	if cancel.load(Ordering::Relaxed) {
		return Err("キャンセルされました");
	}
	if resolved.local_path.is_some() {
		return Ok(PreloadedTrack {
			resolved,
			initial_chunk: Vec::new(),
			initial_eof: false,
		});
	}
	let (initial_chunk, initial_eof) = stream::fetch_initial_chunk(
		&resolved.stream_url,
		resolved.user_agent.as_deref(),
		resolved.ip_family,
		resolved.content_length,
		cancel,
	)
	.unwrap_or_default();
	Ok(PreloadedTrack {
		resolved,
		initial_chunk,
		initial_eof,
	})
}

#[allow(clippy::too_many_arguments)]
fn engine_loop(
	rx: Receiver<AudioCommand>,
	events: Sender<EcoEvent>,
	wake: Arc<dyn Fn() + Send + Sync>,
	track_cancel: Arc<AtomicBool>,
	prefetch_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
	pause_state: Arc<(Mutex<bool>, Condvar)>,
	volume: Arc<AtomicU32>,
	ab_loop: Arc<(AtomicU64, AtomicU64)>,
) {
	let mut queue: Vec<Track> = Vec::new();
	let mut index: usize = 0;
	let mut repeat = RepeatMode::Off;
	let mut playing = false;
	let mut prefetch: Option<PrefetchState> = None;
	let mut sink: Option<AudioSink> = None;
	let mut current_resolved: Option<ResolvedTrack> = None;
	let mut current_webm_params: Option<(u64, Option<u64>)> = None;
	let mut pending_seek: Option<f64> = None;

	loop {
		// キューが空または停止中はデバイスを解放して完全スリープ（0.0% CPU）
		if !playing || queue.is_empty() {
			sink = None;
			current_resolved = None;
			current_webm_params = None;
			pending_seek = None;
			match rx.recv() {
				Ok(cmd) => {
					if !apply_command(
						cmd,
						&mut queue,
						&mut index,
						&mut repeat,
						&mut playing,
						&mut prefetch,
						&mut current_resolved,
						&mut current_webm_params,
						&mut pending_seek,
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
				&mut current_resolved,
				&mut current_webm_params,
				&mut pending_seek,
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
			match repeat {
				RepeatMode::All => index = 0,
				RepeatMode::One => index = queue.len() - 1,
				RepeatMode::Off | RepeatMode::AbLoop => {
					playing = false;
					sink = None;
					current_resolved = None;
					current_webm_params = None;
					pending_seek = None;
					store_ab_loop(&ab_loop, None);
					emit_mpv_event(&events, wake.as_ref(), json!({"event": "idle"}));
					crate::trim_heap();
					continue;
				}
			}
		}

		track_cancel.store(false, Ordering::SeqCst);
		let current_track = queue[index].clone();
		let current_key = current_track.key();
		let seek_secs = pending_seek.take().unwrap_or(0.0);

		// 同一トラック内のシークなら解決済みメタデータを即再利用（yt-dlp再実行 0ms）
		let (resolved, initial_chunk, initial_eof, is_seek_reuse) =
			if let Some(cached) = current_resolved.as_ref().filter(|r| r.key == current_key) {
				emit_mpv_prop(&events, wake.as_ref(), "time-pos", json!(seek_secs));
				(cached.clone(), Vec::new(), false, true)
			} else {
				current_webm_params = None;
				emit_mpv_prop(
					&events,
					wake.as_ref(),
					"media-title",
					json!(&*current_track.title),
				);
				if let Some(thumb) = current_track.thumbnail_url() {
					emit_mpv_prop(
						&events,
						wake.as_ref(),
						"thumbnail-url",
						json!({"key": &current_key, "url": thumb}),
					);
				}
				emit_mpv_prop(&events, wake.as_ref(), "time-pos", json!(seek_secs));
				emit_mpv_prop(&events, wake.as_ref(), "duration", json!(0.0));

				// 先行プリロード済みの次曲（URL + 先頭 512 KiB 音声データ）があれば 0ms で再利用する
				*prefetch_cancel.lock().unwrap() = None;
				let preloaded = match prefetch.take() {
					Some(pf) if pf.key == current_key => {
						while !pf.handle.is_finished() {
							if track_cancel.load(Ordering::Relaxed) {
								pf.cancel.store(true, Ordering::SeqCst);
								break;
							}
							std::thread::sleep(Duration::from_millis(15));
						}
						if track_cancel.load(Ordering::Relaxed) {
							let _ = pf.handle.join();
							Err("キャンセルされました")
						} else {
							match pf.handle.join() {
								Ok(res) => res,
								Err(_) => resolver::resolve_track_source(&current_track, &track_cancel)
									.map(|resolved| PreloadedTrack {
										resolved,
										initial_chunk: Vec::new(),
										initial_eof: false,
									}),
							}
						}
					}
					Some(pf) => {
						pf.cancel.store(true, Ordering::SeqCst);
						let _ = pf.handle.join();
						resolver::resolve_track_source(&current_track, &track_cancel).map(|resolved| {
							PreloadedTrack {
								resolved,
								initial_chunk: Vec::new(),
								initial_eof: false,
							}
						})
					}
					None => resolver::resolve_track_source(&current_track, &track_cancel).map(|resolved| {
						PreloadedTrack {
							resolved,
							initial_chunk: Vec::new(),
							initial_eof: false,
						}
					}),
				};

				let preloaded = match preloaded {
					Ok(p) => p,
					Err(_) if track_cancel.load(Ordering::Relaxed) => continue,
					Err(_) => {
						current_resolved = None;
						emit_mpv_event(
							&events,
							wake.as_ref(),
							json!({"event": "end-file", "reason": "error"}),
						);
						if repeat == RepeatMode::One {
							playing = false;
							sink = None;
							emit_mpv_event(&events, wake.as_ref(), json!({"event": "idle"}));
						} else {
							index += 1;
						}
						continue;
					}
				};
				(
					preloaded.resolved,
					preloaded.initial_chunk,
					preloaded.initial_eof,
					false,
				)
			};

		current_resolved = Some(resolved.clone());

		if !is_seek_reuse {
			if !resolved.title.is_empty() {
				emit_mpv_prop(&events, wake.as_ref(), "media-title", json!(&resolved.title));
			}
			if let Some(thumb) = &resolved.thumbnail_url {
				emit_mpv_prop(
					&events,
					wake.as_ref(),
					"thumbnail-url",
					json!({"key": &resolved.key, "url": thumb}),
				);
			}
			if let Some(dur) = resolved.duration_secs {
				emit_mpv_prop(&events, wake.as_ref(), "duration", json!(dur));
			}
		}

		// 次曲があれば再生開始と同時に URL 解決＋先頭 512 KiB 音声データのプリロードをバックグラウンド開始
		if prefetch.is_none() {
			let next_idx = match repeat {
				RepeatMode::One => Some(index),
				RepeatMode::All => {
					if index + 1 < queue.len() {
						Some(index + 1)
					} else if !queue.is_empty() {
						Some(0)
					} else {
						None
					}
				}
				RepeatMode::Off | RepeatMode::AbLoop => {
					if index + 1 < queue.len() {
						Some(index + 1)
					} else {
						None
					}
				}
			};
			if let Some(ni) = next_idx {
				let next_track = queue[ni].clone();
				let next_key = next_track.key();
				let pf_cancel = Arc::new(AtomicBool::new(false));
				*prefetch_cancel.lock().unwrap() = Some(Arc::clone(&pf_cancel));
				let pf_cancel_w = Arc::clone(&pf_cancel);
				let handle =
					std::thread::spawn(move || resolve_and_preload(&next_track, &pf_cancel_w));
				prefetch = Some(PrefetchState {
					key: next_key,
					cancel: pf_cancel,
					handle,
				});
			}
		}

		if sink.is_none() {
			sink = AudioSink::open();
		}
		let Some(active_sink) = sink.as_mut() else {
			emit_mpv_event(
				&events,
				wake.as_ref(),
				json!({"event": "end-file", "reason": "error"}),
			);
			playing = false;
			continue;
		};

		let outcome = if let Some(local_path) = &resolved.local_path {
			play_local_file(
				local_path,
				seek_secs,
				active_sink,
				&events,
				&wake,
				&track_cancel,
				&pause_state,
				&volume,
				&ab_loop,
			)
		} else if resolved.is_webm_opus {
			play_webm_opus(
				&resolved,
				initial_chunk,
				initial_eof,
				seek_secs,
				&mut current_webm_params,
				active_sink,
				&events,
				&wake,
				&track_cancel,
				&pause_state,
				&volume,
				&ab_loop,
			)
		} else {
			play_ffmpeg_pcm(
				&resolved,
				initial_chunk,
				initial_eof,
				seek_secs,
				active_sink,
				&events,
				&wake,
				&track_cancel,
				&pause_state,
				&volume,
				&ab_loop,
			)
		};

		match outcome {
			PlayOutcome::LoopTo(target_a) => {
				pending_seek = Some(target_a);
			}
			PlayOutcome::Finished => {
				if repeat == RepeatMode::AbLoop
					&& let Some((a, _)) = load_ab_loop(&ab_loop)
				{
					pending_seek = Some(a);
				} else if repeat != RepeatMode::One {
					index += 1;
					current_resolved = None;
					current_webm_params = None;
					store_ab_loop(&ab_loop, None);
				}
			}
			PlayOutcome::Error => {
				sink = None;
				current_resolved = None;
				current_webm_params = None;
				store_ab_loop(&ab_loop, None);
				emit_mpv_event(
					&events,
					wake.as_ref(),
					json!({"event": "end-file", "reason": "error"}),
				);
				if repeat == RepeatMode::One {
					playing = false;
					emit_mpv_event(&events, wake.as_ref(), json!({"event": "idle"}));
				} else {
					index += 1;
				}
			}
			PlayOutcome::Interrupted => {
				if let Some(s) = sink.as_mut() {
					s.drop_buffered();
				}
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
	repeat: &mut RepeatMode,
	playing: &mut bool,
	prefetch: &mut Option<PrefetchState>,
	current_resolved: &mut Option<ResolvedTrack>,
	current_webm_params: &mut Option<(u64, Option<u64>)>,
	pending_seek: &mut Option<f64>,
	events: &Sender<EcoEvent>,
	wake: &dyn Fn(),
	pause_state: &(Mutex<bool>, Condvar),
) -> bool {
	match cmd {
		AudioCommand::LoadQueue {
			tracks,
			start_index,
			repeat: r,
		} => {
			if let Some(pf) = prefetch.take() {
				pf.cancel.store(true, Ordering::SeqCst);
				let _ = pf.handle.join();
			}
			*current_resolved = None;
			*current_webm_params = None;
			*pending_seek = None;
			*queue = tracks;
			*index = if queue.is_empty() {
				0
			} else {
				start_index.min(queue.len() - 1)
			};
			*repeat = r;
			*playing = !queue.is_empty();
			*pause_state.0.lock().unwrap() = false;
			true
		}
		AudioCommand::Seek(secs) => {
			if *playing && !queue.is_empty() {
				*pending_seek = Some(secs.max(0.0));
			}
			true
		}
		AudioCommand::Next => {
			*current_resolved = None;
			*current_webm_params = None;
			*pending_seek = None;
			if !queue.is_empty() {
				if *index + 1 < queue.len() {
					*index += 1;
				} else if *repeat != RepeatMode::Off {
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
			*current_resolved = None;
			*current_webm_params = None;
			*pending_seek = None;
			if !queue.is_empty() {
				if *index > 0 {
					*index -= 1;
				} else if *repeat != RepeatMode::Off {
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
			*current_resolved = None;
			*current_webm_params = None;
			*pending_seek = None;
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
	LoopTo(f64),
	Interrupted,
	Error,
}

#[allow(clippy::too_many_arguments)]
fn play_webm_opus(
	track: &ResolvedTrack,
	initial_chunk: Vec<u8>,
	initial_eof: bool,
	seek_secs: f64,
	webm_params: &mut Option<(u64, Option<u64>)>,
	sink: &mut AudioSink,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
	volume: &AtomicU32,
	ab_loop: &(AtomicU64, AtomicU64),
) -> PlayOutcome {
	let Some(mut decoder) = OpusDecoder::new() else {
		return PlayOutcome::Error;
	};
	// 途中シーク: HTTP Range 推定オフセット＋WebM Cluster 同期（最大2回補正）で高速シーク
	if seek_secs > 0.5
		&& let (Some(dur), Some(clen)) = (track.duration_secs, track.content_length)
		&& dur > 1.0
		&& clen > 65_536
	{
		let (ts_scale, audio_trk) = webm_params.unwrap_or((1_000_000, Some(1)));
		let mut frac = (seek_secs / dur).clamp(0.0, 0.992);
		for attempt in 0..2 {
			if cancel.load(Ordering::Relaxed) {
				return PlayOutcome::Interrupted;
			}
			let est_offset = ((frac * clen as f64) as u64).saturating_sub(32 * 1024);
			let ev_cb = events.clone();
			let wake_cb = Arc::clone(wake);
			let stream = ChunkedHttpsStream::start_at_offset(
				track.stream_url.clone(),
				track.user_agent.clone(),
				track.ip_family,
				track.content_length,
				est_offset,
				Arc::clone(cancel),
				Some(Box::new(move |buffering| {
					emit_mpv_prop(&ev_cb, wake_cb.as_ref(), "paused-for-cache", json!(buffering));
				})),
			);
			let mut demux = WebmDemuxer::with_seek_params(stream, ts_scale, audio_trk);
			if !matches!(demux.sync_to_next_cluster(), Ok(true)) {
				break;
			}
			match demux.next_frame() {
				Ok(Some(first)) => {
					// VBR 偏りで目標より 3 秒以上先に飛んだ場合のみ 1 回だけ手前へ補正
					if attempt == 0 && first.timestamp_secs > seek_secs + 3.0 && est_offset > 0 {
						let ratio = (seek_secs / first.timestamp_secs).clamp(0.0, 0.95);
						frac = (frac * ratio * 0.90).max(0.0);
						continue;
					}
					return decode_webm_loop(
						demux,
						Some(first),
						seek_secs,
						&mut decoder,
						sink,
						true,
						webm_params,
						events,
						wake,
						cancel,
						pause_state,
						volume,
						ab_loop,
					);
				}
				Ok(None) | Err(_) => {
					if cancel.load(Ordering::Relaxed) {
						return PlayOutcome::Interrupted;
					}
					break;
				}
			}
		}
	}

	let ev_cb = events.clone();
	let wake_cb = Arc::clone(wake);
	let stream = ChunkedHttpsStream::start_with_prefix(
		track.stream_url.clone(),
		track.user_agent.clone(),
		track.ip_family,
		track.content_length,
		initial_chunk,
		initial_eof,
		Arc::clone(cancel),
		Some(Box::new(move |buffering| {
			emit_mpv_prop(&ev_cb, wake_cb.as_ref(), "paused-for-cache", json!(buffering));
		})),
	);
	let demux = WebmDemuxer::new(stream);
	decode_webm_loop(
		demux,
		None,
		seek_secs,
		&mut decoder,
		sink,
		track.duration_secs.is_some(),
		webm_params,
		events,
		wake,
		cancel,
		pause_state,
		volume,
		ab_loop,
	)
}

#[allow(clippy::too_many_arguments)]
fn decode_webm_loop<R: Read>(
	mut demux: WebmDemuxer<R>,
	mut prefetched_first: Option<webm::AudioFrame>,
	min_timestamp_secs: f64,
	decoder: &mut OpusDecoder,
	sink: &mut AudioSink,
	mut duration_reported: bool,
	webm_params: &mut Option<(u64, Option<u64>)>,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
	volume: &AtomicU32,
	ab_loop: &(AtomicU64, AtomicU64),
) -> PlayOutcome {
	let mut pcm = vec![0i16; MAX_FRAME_SAMPLES * OPUS_CHANNELS as usize];
	let mut started = false;
	let mut last_sec: Option<u64> = None;

	loop {
		if cancel.load(Ordering::Relaxed) {
			return PlayOutcome::Interrupted;
		}
		if wait_if_paused(sink, events, wake.as_ref(), cancel, pause_state) {
			return PlayOutcome::Interrupted;
		}

		let next_res = if let Some(f) = prefetched_first.take() {
			Ok(Some(f))
		} else {
			demux.next_frame()
		};

		match next_res {
			Ok(Some(frame)) => {
				if webm_params.is_none() {
					*webm_params = Some((demux.timestamp_scale_ns(), demux.audio_track_number()));
				}
				if !duration_reported
					&& let Some(dur) = demux.duration_secs
				{
					duration_reported = true;
					emit_mpv_prop(events, wake.as_ref(), "duration", json!(dur));
				}
				// シーク目標時刻より前のフレームはデコードせず高速スキップ
				if min_timestamp_secs > 0.5 && frame.timestamp_secs + 0.04 < min_timestamp_secs {
					continue;
				}
				// A-B ループ終端到達時は即座に始点 A へ戻る
				if let Some((a, b)) = load_ab_loop(ab_loop)
					&& frame.timestamp_secs >= b
				{
					return PlayOutcome::LoopTo(a);
				}
				let Some(samples) = decoder.decode(&frame.data, &mut pcm) else {
					continue;
				};
				if !started {
					started = true;
					emit_mpv_event(events, wake.as_ref(), json!({"event": "file-loaded"}));
				}
				let vol = load_volume(volume);
				let total_samples = samples * OPUS_CHANNELS as usize;
				for s in &mut pcm[..total_samples] {
					*s = (*s as f32 * vol) as i16;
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

/// 一時停止中はデバイスバッファを解放し、Condvarで完全スリープ（0.0% CPU）。キャンセル時は `true`。
fn wait_if_paused(
	sink: &mut AudioSink,
	events: &Sender<EcoEvent>,
	wake: &dyn Fn(),
	cancel: &AtomicBool,
	pause_state: &(Mutex<bool>, Condvar),
) -> bool {
	let (lock, cv) = pause_state;
	let mut paused = lock.lock().unwrap();
	if *paused {
		sink.drop_buffered();
		emit_mpv_prop(events, wake, "pause", json!(true));
		while *paused && !cancel.load(Ordering::Relaxed) {
			paused = cv.wait(paused).unwrap();
		}
		if cancel.load(Ordering::Relaxed) {
			return true;
		}
		emit_mpv_prop(events, wake, "pause", json!(false));
	}
	false
}

/// ローカル音声ファイル再生（先頭 WebM/Opus は直読み、シーク・MP3/FLAC/OGG/M4A/WAV 等は単発 `ffmpeg`）。
#[allow(clippy::too_many_arguments)]
fn play_local_file(
	path: &Path,
	seek_secs: f64,
	sink: &mut AudioSink,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
	volume: &AtomicU32,
	ab_loop: &(AtomicU64, AtomicU64),
) -> PlayOutcome {
	// .webm ファイルかつ先頭再生なら外部プロセス無しで直接再生を試みる
	if seek_secs <= 0.1
		&& path
			.extension()
			.and_then(|e| e.to_str())
			.is_some_and(|e| e.eq_ignore_ascii_case("webm"))
		&& let Ok(file) = File::open(path)
		&& let Some(mut decoder) = OpusDecoder::new()
	{
		let mut dummy_params = None;
		let out = decode_webm_loop(
			WebmDemuxer::new(BufReader::with_capacity(64 * 1024, file)),
			None,
			0.0,
			&mut decoder,
			sink,
			false,
			&mut dummy_params,
			events,
			wake,
			cancel,
			pause_state,
			volume,
			ab_loop,
		);
		if !matches!(out, PlayOutcome::Error) {
			return out;
		}
	}

	if player::find_executable("ffmpeg").is_none() {
		return PlayOutcome::Error;
	}
	let mut cmd = Command::new("ffmpeg");
	cmd.args(["-v", "error", "-nostdin"]);
	if seek_secs > 0.1 {
		cmd.args(["-ss", &format!("{seek_secs:.3}")]);
	}
	cmd
		.arg("-i")
		.arg(path)
		.args(["-vn", "-f", "s16le", "-ac", "2", "-ar", "48000", "pipe:1"])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);
	let Ok(mut child) = cmd.spawn() else {
		return PlayOutcome::Error;
	};
	let pid = child.id() as libc::pid_t;
	let Some(stdout) = child.stdout.take() else {
		unsafe {
			libc::kill(-pid, libc::SIGKILL);
		}
		let _ = child.wait();
		return PlayOutcome::Error;
	};
	let outcome = pump_pcm_stdout(
		stdout,
		seek_secs,
		sink,
		events,
		wake,
		cancel,
		pause_state,
		volume,
		ab_loop,
	);
	unsafe {
		libc::kill(-pid, libc::SIGKILL);
	}
	let _ = child.wait();
	outcome
}

/// WebM/Opus 以外の稀なリモート音声形式（M4A/MP3 等）向けの単発 `ffmpeg` PCM フォールバック。
#[allow(clippy::too_many_arguments)]
fn play_ffmpeg_pcm(
	track: &ResolvedTrack,
	initial_chunk: Vec<u8>,
	initial_eof: bool,
	seek_secs: f64,
	sink: &mut AudioSink,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
	volume: &AtomicU32,
	ab_loop: &(AtomicU64, AtomicU64),
) -> PlayOutcome {
	if player::find_executable("ffmpeg").is_none() {
		return PlayOutcome::Error;
	}
	let mut cmd = Command::new("ffmpeg");
	cmd.args(["-v", "error", "-nostdin", "-i", "pipe:0"]);
	if seek_secs > 0.1 {
		cmd.args(["-ss", &format!("{seek_secs:.3}")]);
	}
	cmd
		.args(["-vn", "-f", "s16le", "-ac", "2", "-ar", "48000", "pipe:1"])
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);
	let Ok(mut child) = cmd.spawn() else {
		return PlayOutcome::Error;
	};
	let pid = child.id() as libc::pid_t;
	let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
		unsafe {
			libc::kill(-pid, libc::SIGKILL);
		}
		let _ = child.wait();
		return PlayOutcome::Error;
	};

	let ev_cb = events.clone();
	let wake_cb = Arc::clone(wake);
	let feeder_cancel = Arc::new(AtomicBool::new(false));
	let mut stream = ChunkedHttpsStream::start_with_prefix(
		track.stream_url.clone(),
		track.user_agent.clone(),
		track.ip_family,
		track.content_length,
		initial_chunk,
		initial_eof,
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

	let outcome = pump_pcm_stdout(
		stdout,
		seek_secs,
		sink,
		events,
		wake,
		cancel,
		pause_state,
		volume,
		ab_loop,
	);

	feeder_cancel.store(true, Ordering::SeqCst);
	unsafe {
		libc::kill(-pid, libc::SIGKILL);
	}
	let _ = child.wait();
	let _ = feeder.join();
	outcome
}

#[allow(clippy::too_many_arguments)]
fn pump_pcm_stdout<R: Read>(
	mut stdout: R,
	base_secs: f64,
	sink: &mut AudioSink,
	events: &Sender<EcoEvent>,
	wake: &Arc<dyn Fn() + Send + Sync>,
	cancel: &Arc<AtomicBool>,
	pause_state: &Arc<(Mutex<bool>, Condvar)>,
	volume: &AtomicU32,
	ab_loop: &(AtomicU64, AtomicU64),
) -> PlayOutcome {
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
		if wait_if_paused(sink, events, wake.as_ref(), cancel, pause_state) {
			outcome = PlayOutcome::Interrupted;
			break;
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
		let vol = load_volume(volume);
		for i in 0..frames * 2 {
			let s = i16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
			pcm[i] = (s as f32 * vol) as i16;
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
		let cur_secs = (base_secs + total_frames as f64 / 48_000.0).max(0.0);
		let sec = cur_secs as u64;
		if last_sec != Some(sec) {
			last_sec = Some(sec);
			emit_mpv_prop(events, wake.as_ref(), "time-pos", json!(sec as f64));
		}
		if let Some((a, b)) = load_ab_loop(ab_loop)
			&& cur_secs >= b
		{
			outcome = PlayOutcome::LoopTo(a);
			break;
		}
	}

	if cancel.load(Ordering::Relaxed) {
		PlayOutcome::Interrupted
	} else {
		if matches!(outcome, PlayOutcome::Finished) && started {
			sink.drain();
		}
		outcome
	}
}
