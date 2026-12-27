//! Eco Music UI 層: アプリ状態・再生制御・サムネイル管理・多言語・記号ボタン・音量スライダー。

pub mod display;
pub mod fonts;
pub mod sw_render;
pub mod theme;

use eco_music::EcoEvent;
use eco_music::audio::{self, AudioEngine};
use eco_music::bookmarks::{self, Bookmark};
use eco_music::extract::{self, Track};
use eco_music::i18n::{Lang, Strings};
#[cfg(unix)]
use eco_music::player::{self, PlayerHandle};
use eco_music::settings::{self, RepeatMode, Settings};
use eco_music::shuffle;
use eco_music::thumbnail;
use eco_music::urls;
use rand::SeedableRng;
use serde_json::{Value, json};
#[cfg(unix)]
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

enum StatusState {
	Ready,
	MissingTools,
	Loading,
	FetchingAudio,
	#[cfg(unix)]
	StartingPlayer,
	Playing,
	Buffering,
	Paused,
	Stopped,
	TrackError,
	Loaded { title: String, count: usize },
	ErrorNotFound,
	ErrorCancelled,
	ErrorTimeout,
	ErrorInvalidInput,
	ErrorLoadFailed,
	Raw(String),
}

enum PlaybackBackend {
	Native(AudioEngine),
	#[cfg(unix)]
	Mpv {
		handle: PlayerHandle,
		ready: bool,
		pending_selected: Option<bool>,
	},
}

pub struct EcoMusic {
	pub ctx: egui::Context,
	wake: Arc<dyn Fn() + Send + Sync>,
	event_tx: mpsc::Sender<EcoEvent>,
	events: Receiver<EcoEvent>,
	lang: Lang,
	use_native_audio: bool,
	backend: Option<PlaybackBackend>,
	playback_active: bool,
	paused: bool,
	volume: f32,
	pre_mute_volume: f32,
	bookmarks: Vec<Bookmark>,
	bookmark_sel: usize,
	url: String,
	tracks: Vec<Track>,
	loaded_url: String,
	loaded_title: String,
	shuffle: bool,
	repeat: RepeatMode,
	busy: bool,
	ready: bool,
	autoplay_after_load: bool,
	generation: u64,
	cancel: Arc<AtomicBool>,
	extraction_thread: Option<std::thread::JoinHandle<()>>,
	selected: Option<usize>,
	now: String,
	now_is_placeholder: bool,
	status: StatusState,
	position: f64,
	duration: f64,
	scrub_pos: Option<f64>,
	thumbnail: Option<egui::TextureHandle>,
	thumbnail_key: Option<String>,
	thumb_generation: u64,
	thumb_cancel: Arc<AtomicBool>,
	thumb_thread: Option<std::thread::JoinHandle<()>>,
	error_popup: Option<String>,
	pub exiting: bool,
}

impl EcoMusic {
	pub fn new(ctx: egui::Context, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
		let (tx, events) = mpsc::channel();
		let use_native_audio = audio::native_available();
		#[cfg(unix)]
		let tools_ok = use_native_audio || player::has_required_tools();
		#[cfg(windows)]
		let tools_ok = use_native_audio;
		let cfg = settings::read(&settings_path());
		let lang = cfg.lang.unwrap_or_else(Lang::detect_system);
		let tr = lang.strings();
		let vol = cfg.volume.clamp(0.0, 1.0);
		let path = playlists_path();
		Self {
			ctx,
			wake,
			event_tx: tx,
			events,
			lang,
			use_native_audio,
			backend: None,
			playback_active: false,
			paused: false,
			volume: vol,
			pre_mute_volume: if vol > 0.01 { vol } else { 0.70 },
			bookmarks: bookmarks::read(&path),
			bookmark_sel: usize::MAX,
			url: String::new(),
			tracks: Vec::new(),
			loaded_url: String::new(),
			loaded_title: String::new(),
			shuffle: cfg.shuffle,
			repeat: cfg.repeat,
			busy: false,
			ready: tools_ok,
			autoplay_after_load: false,
			generation: 0,
			cancel: Arc::new(AtomicBool::new(false)),
			extraction_thread: None,
			selected: None,
			now: tr.now_placeholder.into(),
			now_is_placeholder: true,
			status: if tools_ok {
				StatusState::Ready
			} else {
				StatusState::MissingTools
			},
			position: 0.0,
			duration: 0.0,
			scrub_pos: None,
			thumbnail: None,
			thumbnail_key: None,
			thumb_generation: 0,
			thumb_cancel: Arc::new(AtomicBool::new(false)),
			thumb_thread: None,
			error_popup: None,
			exiting: false,
		}
	}

	pub fn window_title(&self) -> &'static str {
		self.lang.strings().window_title
	}

	fn tr(&self) -> &'static Strings {
		self.lang.strings()
	}

	/// 現在の選択言語に応じたステータス文字列を動的に生成する（言語切替時に即時100%翻訳）。
	fn status_text(&self) -> String {
		let tr = self.tr();
		match &self.status {
			StatusState::Ready => tr.status_ready.to_owned(),
			StatusState::MissingTools => tr.status_missing_tools.to_owned(),
			StatusState::Loading => tr.status_loading.to_owned(),
			StatusState::FetchingAudio => tr.status_fetching_audio.to_owned(),
			#[cfg(unix)]
			StatusState::StartingPlayer => tr.status_starting_player.to_owned(),
			StatusState::Playing => {
				if self.use_native_audio {
					tr.status_playing_native.to_owned()
				} else {
					tr.status_playing_mpv.to_owned()
				}
			}
			StatusState::Buffering => tr.status_buffering.to_owned(),
			StatusState::Paused => tr.status_paused.to_owned(),
			StatusState::Stopped => tr.status_stopped.to_owned(),
			StatusState::TrackError => tr.status_track_error.to_owned(),
			StatusState::Loaded { title, count } => {
				format!("{title} · {count}{}", tr.tracks_suffix)
			}
			StatusState::ErrorNotFound => tr.err_ytdlp_not_found.to_owned(),
			StatusState::ErrorCancelled => tr.err_cancelled.to_owned(),
			StatusState::ErrorTimeout => tr.err_timeout.to_owned(),
			StatusState::ErrorInvalidInput => tr.err_invalid_input.to_owned(),
			StatusState::ErrorLoadFailed => tr.err_load_failed.to_owned(),
			StatusState::Raw(s) => s.clone(),
		}
	}

	fn persist_settings(&self) {
		let s = Settings {
			lang: Some(self.lang),
			volume: self.volume,
			shuffle: self.shuffle,
			repeat: self.repeat,
		};
		let _ = settings::save(&settings_path(), &s);
	}

	/// 起動引数で渡されたURLまたはローカルパスを設定し、読み込みを開始する。
	pub fn open_initial_url(&mut self, url: String, autoplay: bool) {
		self.url = url;
		self.load_with_autoplay(autoplay);
	}

	/// ウィンドウへドラッグ＆ドロップされたローカルファイル・フォルダを即座に読み込んで再生する。
	pub fn open_dropped_path(&mut self, path: PathBuf) {
		self.url = path.to_string_lossy().into_owned();
		self.load_with_autoplay(true);
	}

	pub fn shutdown(&mut self) {
		self.cancel.store(true, Ordering::SeqCst);
		self.thumb_cancel.store(true, Ordering::SeqCst);
		self.stop_player();
		if let Some(thread) = self.extraction_thread.take() {
			let _ = thread.join();
		}
		if let Some(thread) = self.thumb_thread.take() {
			let _ = thread.join();
		}
	}

	fn stop_player(&mut self) {
		if let Some(backend) = self.backend.take() {
			match backend {
				PlaybackBackend::Native(mut engine) => engine.close(),
				#[cfg(unix)]
				PlaybackBackend::Mpv { mut handle, .. } => handle.close(),
			}
		}
		self.playback_active = false;
		self.paused = false;
		self.scrub_pos = None;
		self.clear_thumbnail();
		self.position = 0.0;
		self.duration = 0.0;
		eco_music::trim_heap();
	}

	fn clear_thumbnail(&mut self) {
		self.thumb_cancel.store(true, Ordering::Relaxed);
		self.thumb_generation += 1;
		self.thumbnail = None;
		self.thumbnail_key = None;
	}

	fn request_thumbnail(&mut self, key: String, source_url_or_path: String) {
		if self.thumbnail_key.as_deref() == Some(key.as_str()) {
			return;
		}
		self.thumb_cancel.store(true, Ordering::Relaxed);
		self.thumb_generation += 1;
		let token = self.thumb_generation;
		self.thumbnail = None;
		self.thumbnail_key = Some(key.clone());
		if self
			.thumb_thread
			.as_ref()
			.is_some_and(std::thread::JoinHandle::is_finished)
			&& let Some(handle) = self.thumb_thread.take()
		{
			let _ = handle.join();
		}
		let cancel = Arc::new(AtomicBool::new(false));
		self.thumb_cancel = cancel.clone();
		let tx = self.event_tx.clone();
		let wake = self.wake.clone();
		self.thumb_thread = Some(std::thread::spawn(move || {
			if let Ok(image) = thumbnail::fetch_thumbnail_source(&source_url_or_path, &cancel)
				&& !cancel.load(Ordering::Relaxed)
				&& tx.send(EcoEvent::Thumbnail { token, key, image }).is_ok()
			{
				wake();
			}
		}));
	}

	fn load(&mut self) {
		self.load_with_autoplay(false);
	}

	fn load_with_autoplay(&mut self, autoplay: bool) {
		if self.busy {
			return;
		}
		let kind = match urls::classify_input(&self.url) {
			Ok(k) => k,
			Err(_) => {
				self.error_popup = Some(self.tr().err_invalid_input.into());
				return;
			}
		};
		let raw = self.url.clone();
		// 単曲リンク・単一ローカルファイルは自動的に即時再生する
		self.autoplay_after_load = autoplay || kind.is_single_track();
		self.busy = true;
		self.generation += 1;
		let token = self.generation;
		self.status = StatusState::Loading;
		if let Some(thread) = self.extraction_thread.take() {
			let _ = thread.join();
		}
		self.cancel.store(false, Ordering::SeqCst);
		let (tx, cancel, wake) = (self.event_tx.clone(), self.cancel.clone(), self.wake.clone());
		self.extraction_thread = Some(std::thread::spawn(move || {
			let result = extract::load_source(&raw, &cancel);
			let event = match result {
				Ok(loaded) => EcoEvent::Loaded {
					token,
					url: loaded.canonical_url,
					title: loaded.title,
					tracks: loaded.tracks,
					is_single_track: loaded.is_single_track,
				},
				Err(e) => {
					let code = match e {
						extract::ExtractError::NotFound => "__NOT_FOUND__",
						extract::ExtractError::Cancelled => "__CANCELLED__",
						extract::ExtractError::Timeout => "__TIMEOUT__",
						extract::ExtractError::Invalid(_) => "__INVALID__",
						extract::ExtractError::Failed(_) => "__FAILED__",
					};
					EcoEvent::LoadError(code.to_owned())
				}
			};
			if tx.send(event).is_ok() {
				wake();
			}
		}));
	}

	fn open_local_dialog(&mut self) {
		let tx = self.event_tx.clone();
		let wake = self.wake.clone();
		let title = self.tr().btn_open_local.to_owned();
		std::thread::spawn(move || {
			let picked = pick_local_via_dialog(&title);
			if let Some(path) = picked
				&& tx.send(EcoEvent::PickedLocalPath(path)).is_ok()
			{
				wake();
			}
		});
	}

	fn play(&mut self, selected: bool) {
		if !self.ready || self.tracks.is_empty() {
			return;
		}
		#[cfg(unix)]
		if !self.use_native_audio {
			self.play_mpv(selected);
			return;
		}
		self.play_native(selected);
	}

	/// 再生順 `(queue_indices, start_index)` を組み立てる。
	/// シャッフル OFF 時は全曲を元の順序で保持し、`start_index = selected` から開始するため
	/// `n` 番目の次は必ず `n + 1` 番目、前へは `n - 1` 番目へ進む。
	fn build_queue_order(&self, selected: bool) -> (Vec<usize>, usize) {
		let selected_index = match (selected, self.selected) {
			(true, Some(i)) if i < self.tracks.len() => Some(i),
			_ => None,
		};
		if !self.shuffle {
			return ((0..self.tracks.len()).collect(), selected_index.unwrap_or(0));
		}
		let mut rng = rand::rngs::StdRng::seed_from_u64(
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos() as u64)
				.unwrap_or(0),
		);
		let order = shuffle::ordered_indices(self.tracks.len(), true, selected_index, &mut rng);
		(order, 0)
	}

	fn play_native(&mut self, selected: bool) {
		let (order, start_index) = self.build_queue_order(selected);
		if order.is_empty() {
			return;
		}
		let first = &self.tracks[order[start_index]];
		self.now = first.title.as_ref().to_owned();
		self.now_is_placeholder = false;
		let first_key = first.key();
		let first_thumb = first.thumbnail_url();
		let queue: Vec<Track> = order.into_iter().map(|i| self.tracks[i].clone()).collect();
		if let Some(thumb) = first_thumb {
			self.request_thumbnail(first_key, thumb);
		} else {
			self.clear_thumbnail();
		}
		if !matches!(self.backend, Some(PlaybackBackend::Native(_))) {
			let engine = AudioEngine::start(self.event_tx.clone(), self.wake.clone(), self.volume);
			self.backend = Some(PlaybackBackend::Native(engine));
		}
		if let Some(PlaybackBackend::Native(engine)) = &self.backend {
			engine.set_volume(self.volume);
			engine.load_queue(queue, start_index, self.repeat);
		}
		self.playback_active = true;
		self.paused = false;
		self.scrub_pos = None;
		self.status = StatusState::FetchingAudio;
	}

	#[cfg(unix)]
	fn play_mpv(&mut self, selected: bool) {
		if self.backend.is_none() {
			let Some(handle) = player::start(self.event_tx.clone(), self.wake.clone()) else {
				return;
			};
			self.backend = Some(PlaybackBackend::Mpv {
				handle,
				ready: false,
				pending_selected: Some(selected),
			});
			self.playback_active = true;
			self.paused = false;
			self.scrub_pos = None;
			self.status = StatusState::StartingPlayer;
			return;
		}
		if let Some(PlaybackBackend::Mpv {
			ready: false,
			pending_selected,
			..
		}) = &mut self.backend
		{
			*pending_selected = Some(selected);
			return;
		}
		self.start_mpv_queue(selected);
	}

	#[cfg(unix)]
	fn start_mpv_queue(&mut self, selected: bool) {
		let (order, start_index) = self.build_queue_order(selected);
		if order.is_empty() {
			return;
		}
		let queue_path = match &self.backend {
			Some(PlaybackBackend::Mpv { handle, .. }) => handle.queue_path(),
			_ => return,
		};
		let write_res = std::fs::File::create(&queue_path).and_then(|file| {
			let mut w = BufWriter::new(file);
			for &idx in &order {
				self.tracks[idx].write_url_line(&mut w)?;
			}
			w.flush()
		});
		if let Err(e) = write_res {
			self.error_popup = Some(format!("{}: {e}", self.tr().err_queue_write_prefix));
			return;
		}
		let first = &self.tracks[order[start_index]];
		self.now = first.title.as_ref().to_owned();
		self.now_is_placeholder = false;
		let first_key = first.key();
		if let Some(thumb) = first.thumbnail_url() {
			self.request_thumbnail(first_key, thumb);
		} else {
			self.clear_thumbnail();
		}
		let queue_str = queue_path.to_string_lossy().into_owned();
		if let Some(PlaybackBackend::Mpv { handle, .. }) = &self.backend {
			handle.command(&[json!("loadlist"), Value::from(queue_str), json!("replace")]);
			if start_index > 0 {
				handle.command(&[
					json!("set_property"),
					json!("playlist-pos"),
					json!(start_index),
				]);
			}
			handle.command(&[json!("set_property"), json!("pause"), json!(false)]);
			handle.command(&[
				json!("set_property"),
				json!("volume"),
				json!((self.volume * 100.0).round()),
			]);
			self.apply_mpv_repeat(handle);
		}
		self.playback_active = true;
		self.paused = false;
		self.scrub_pos = None;
		self.status = StatusState::FetchingAudio;
	}

	fn transport_seek(&mut self, target_secs: f64) {
		let clamped = if self.duration > 0.0 {
			target_secs.clamp(0.0, (self.duration - 0.5).max(0.0))
		} else {
			target_secs.max(0.0)
		};
		self.position = clamped;
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.seek(clamped),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("seek"), json!(clamped), json!("absolute")]);
			}
			None => {}
		}
	}

	#[cfg(unix)]
	fn apply_mpv_repeat(&self, handle: &PlayerHandle) {
		let (loop_pl, loop_file) = match self.repeat {
			RepeatMode::Off => ("no", "no"),
			RepeatMode::All => ("inf", "no"),
			RepeatMode::One => ("no", "inf"),
		};
		handle.command(&[
			json!("set_property"),
			json!("loop-playlist"),
			Value::from(loop_pl),
		]);
		handle.command(&[
			json!("set_property"),
			json!("loop-file"),
			Value::from(loop_file),
		]);
	}

	fn set_repeat(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.set_repeat(self.repeat),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => self.apply_mpv_repeat(handle),
			None => {}
		}
	}

	fn apply_volume(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.set_volume(self.volume),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => handle.command(&[
				json!("set_property"),
				json!("volume"),
				json!((self.volume * 100.0).round()),
			]),
			None => {}
		}
	}

	fn toggle_mute(&mut self) {
		if self.volume > 0.001 {
			self.pre_mute_volume = self.volume;
			self.volume = 0.0;
		} else {
			self.volume = if self.pre_mute_volume > 0.01 {
				self.pre_mute_volume
			} else {
				0.70
			};
		}
		self.apply_volume();
		self.persist_settings();
	}

	fn transport_prev(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.prev(),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("playlist-prev"), json!("weak")]);
			}
			None => {}
		}
	}

	fn transport_toggle_pause(&mut self) {
		self.paused = !self.paused;
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.toggle_pause(),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("cycle"), json!("pause")]);
			}
			None => {}
		}
	}

	fn transport_next(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.next(),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("playlist-next"), json!("weak")]);
			}
			None => {}
		}
	}

	fn save(&mut self) {
		let url = match urls::normalize_bookmark_url(&self.url) {
			Ok(u) => u,
			Err(_) => {
				self.error_popup = Some(self.tr().err_invalid_input.into());
				return;
			}
		};
		if url != self.loaded_url {
			self.error_popup = Some(self.tr().err_load_first.into());
			return;
		}
		self.bookmarks.retain(|b| b.url != url);
		self.bookmarks.push(Bookmark {
			title: self.loaded_title.clone(),
			url,
		});
		let excess = self
			.bookmarks
			.len()
			.saturating_sub(bookmarks::MAX_BOOKMARKS);
		self.bookmarks.drain(0..excess);
		self.bookmark_sel = self.bookmarks.len() - 1;
		if let Err(e) = bookmarks::save(&playlists_path(), &self.bookmarks) {
			self.error_popup = Some(format!("{}: {e}", self.tr().err_save_prefix));
		}
	}

	fn remove(&mut self) {
		if self.bookmark_sel >= self.bookmarks.len() {
			return;
		}
		self.bookmarks.remove(self.bookmark_sel);
		self.bookmark_sel = usize::MAX;
		if let Err(e) = bookmarks::save(&playlists_path(), &self.bookmarks) {
			self.error_popup = Some(format!("{}: {e}", self.tr().err_save_prefix));
		}
	}

	pub fn drain_events(&mut self) {
		for _ in 0..200 {
			match self.events.try_recv() {
				Ok(event) => self.handle_event(event),
				Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
			}
		}
	}

	pub fn handle_event(&mut self, event: EcoEvent) {
		match event {
			#[cfg(unix)]
			EcoEvent::Ready => {
				self.ready = true;
				let mut pending = None;
				if let Some(PlaybackBackend::Mpv {
					ready,
					pending_selected,
					..
				}) = &mut self.backend
				{
					*ready = true;
					pending = pending_selected.take();
				}
				if let Some(selected) = pending {
					self.start_mpv_queue(selected);
				} else {
					self.status = StatusState::Ready;
				}
			}
			EcoEvent::PlayerError(msg) => {
				self.backend = None;
				self.playback_active = false;
				self.paused = false;
				self.scrub_pos = None;
				self.clear_thumbnail();
				self.position = 0.0;
				self.duration = 0.0;
				self.status = StatusState::Raw(msg);
			}
			EcoEvent::LoadError(msg) => {
				self.busy = false;
				self.autoplay_after_load = false;
				self.status = match msg.as_str() {
					"__NOT_FOUND__" => StatusState::ErrorNotFound,
					"__CANCELLED__" => StatusState::ErrorCancelled,
					"__TIMEOUT__" => StatusState::ErrorTimeout,
					"__INVALID__" => StatusState::ErrorInvalidInput,
					"__FAILED__" => StatusState::ErrorLoadFailed,
					_ => StatusState::Raw(msg),
				};
			}
			EcoEvent::Loaded {
				token,
				url,
				title,
				tracks,
				is_single_track,
			} => {
				self.busy = false;
				if token != self.generation {
					return;
				}
				self.loaded_url = url;
				self.loaded_title = title.clone();
				self.tracks = tracks;
				self.selected = None;
				self.status = StatusState::Loaded {
					title,
					count: self.tracks.len(),
				};
				eco_music::trim_heap();
				if self.autoplay_after_load || is_single_track {
					self.autoplay_after_load = false;
					self.play(false);
				}
			}
			EcoEvent::Thumbnail { token, key, image } => {
				if token != self.thumb_generation || self.thumbnail_key.as_deref() != Some(key.as_str()) {
					return;
				}
				let color_img =
					egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
				self.thumbnail = Some(self.ctx.load_texture(
					"thumb",
					color_img,
					egui::TextureOptions::LINEAR,
				));
			}
			EcoEvent::PickedLocalPath(path) => {
				self.url = path;
				self.load_with_autoplay(true);
			}
			EcoEvent::Mpv(value) => self.handle_playback_event(value),
		}
	}

	fn handle_playback_event(&mut self, value: Value) {
		let Some(obj) = value.as_object() else {
			return;
		};
		match obj.get("event").and_then(Value::as_str) {
			Some("property-change") => {
				let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
				let data = obj.get("data");
				match name {
					"media-title" => {
						if let Some(title) = data.and_then(Value::as_str) {
							self.now = title.to_owned();
							self.now_is_placeholder = false;
						}
					}
					"thumbnail-url" => {
						if let Some(map) = data.and_then(Value::as_object)
							&& let (Some(key), Some(url)) = (
								map.get("key").and_then(Value::as_str),
								map.get("url").and_then(Value::as_str),
							) {
							self.request_thumbnail(key.to_owned(), url.to_owned());
						}
					}
					"path" => {
						if let Some(path) = data.and_then(Value::as_str)
							&& let Some(id) = urls::video_id_from_url(path)
						{
							let id_s = std::str::from_utf8(&id).unwrap_or("");
							if let Some(url) = urls::thumbnail_url(id_s) {
								self.request_thumbnail(format!("yt:{id_s}"), url);
							}
						}
					}
					"time-pos" => {
						self.position = data.and_then(Value::as_f64).unwrap_or(0.0);
					}
					"duration" => {
						self.duration = data.and_then(Value::as_f64).unwrap_or(0.0);
					}
					"paused-for-cache" => {
						if data == Some(&Value::Bool(true)) {
							self.status = StatusState::Buffering;
						} else {
							self.status = StatusState::Playing;
						}
					}
					"pause" => {
						if data == Some(&Value::Bool(true)) {
							self.paused = true;
							self.status = StatusState::Paused;
						} else {
							self.paused = false;
							self.status = StatusState::Playing;
						}
					}
					_ => {}
				}
			}
			Some("file-loaded") => {
				self.playback_active = true;
				self.paused = false;
				self.status = StatusState::Playing;
			}
			Some("end-file") if obj.get("reason") == Some(&json!("error")) => {
				self.status = StatusState::TrackError;
			}
			Some("idle") => {
				self.playback_active = false;
				self.paused = false;
				self.scrub_pos = None;
				self.position = 0.0;
				self.duration = 0.0;
				self.clear_thumbnail();
				self.status = StatusState::Stopped;
			}
			_ => {}
		}
	}

	pub fn show_ui(&mut self, ui: &mut egui::Ui) {
		self.show_error_modal(ui);
		let (play_clicked, stop_clicked) = self.show_playback_panel(ui);
		let play_selected = self.show_playlist_panel(ui);

		// ウィンドウ最外周に 1px クラシック凸ベベル（上・左＝白、下・右＝濃灰）を重ねる
		let vp = theme::snap_rect(ui.ctx().content_rect());
		let p = ui.ctx().layer_painter(egui::LayerId::new(
			egui::Order::Foreground,
			egui::Id::new("legacy_window_bevel"),
		));
		p.rect_filled(
			egui::Rect::from_min_max(vp.min, egui::Pos2::new(vp.max.x - 1.0, vp.min.y + 1.0)),
			egui::CornerRadius::ZERO,
			theme::palette::BEVEL_LIGHT,
		);
		p.rect_filled(
			egui::Rect::from_min_max(vp.min, egui::Pos2::new(vp.min.x + 1.0, vp.max.y - 1.0)),
			egui::CornerRadius::ZERO,
			theme::palette::BEVEL_LIGHT,
		);
		p.rect_filled(
			egui::Rect::from_min_max(
				egui::Pos2::new(vp.min.x, vp.max.y - 1.0),
				vp.max,
			),
			egui::CornerRadius::ZERO,
			theme::palette::BEVEL_DARK,
		);
		p.rect_filled(
			egui::Rect::from_min_max(
				egui::Pos2::new(vp.max.x - 1.0, vp.min.y),
				vp.max,
			),
			egui::CornerRadius::ZERO,
			theme::palette::BEVEL_DARK,
		);

		if stop_clicked {
			self.stop_player();
			self.status = StatusState::Stopped;
		}
		if play_clicked {
			// リストで曲を選択済みならその曲（n番目）から再生を開始する
			self.play(self.selected.is_some());
		}
		if play_selected {
			self.play(true);
		}
	}

	fn show_error_modal(&mut self, ui: &mut egui::Ui) {
		if let Some(message) = self.error_popup.clone() {
			let tr = self.tr();
			egui::Window::new(tr.err_title)
				.collapsible(false)
				.resizable(false)
				.anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
				.frame(
					egui::Frame::NONE
						.fill(theme::palette::BG)
						.inner_margin(egui::Margin::same(8))
						.stroke(egui::Stroke::new(1.0, theme::palette::BEVEL_DARK)),
				)
				.show(ui.ctx(), |ui| {
					ui.set_min_width(280.0);
					ui.label(&message);
					ui.add_space(6.0);
					ui.vertical_centered(|ui| {
						if theme::bevel_button(ui, tr.ok).clicked() {
							self.error_popup = None;
						}
					});
				});
		}
	}

	fn show_playback_panel(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
		let mut play_clicked = false;
		let mut stop_clicked = false;
		let tr = self.tr();
		egui::Panel::bottom("playback")
			.frame(
				egui::Frame::NONE
					.fill(theme::palette::BG)
					.inner_margin(egui::Margin::symmetric(6, 5)),
			)
			.show(ui, |ui| {
				// 上端にクラシック 2px 立体仕切り線
				theme::etched_separator(ui);
				ui.add_space(2.0);

				// トランスポート記号ボタン＋シャッフル/リピート記号＋音量スライダー
				let btn_sz = egui::vec2(28.0, 24.0);
				let pp_sz = egui::vec2(32.0, 24.0);
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);

					// ▶（再生・最初から）
					if ui
						.add_enabled_ui(self.ready && !self.tracks.is_empty(), |ui| {
							theme::icon_button(ui, theme::Icon::Play, false, btn_sz, tr.tip_play)
						})
						.inner
						.clicked()
					{
						play_clicked = true;
					}

					let active = self.ready && self.backend.is_some() && self.playback_active;
					ui.add_enabled_ui(active, |ui| {
						// |◀（前へ）
						if theme::icon_button(ui, theme::Icon::Prev, false, btn_sz, tr.tip_prev)
							.clicked()
						{
							self.transport_prev();
						}
						// ❚❚（再生中）または ▶❚❚（一時停止・待機中）— ▶ とは常に別記号
						let pp_icon = if active && !self.paused {
							theme::Icon::Pause
						} else {
							theme::Icon::PlayPause
						};
						if theme::icon_button(
							ui,
							pp_icon,
							active && self.paused,
							pp_sz,
							tr.tip_play_pause,
						)
						.clicked()
						{
							self.transport_toggle_pause();
						}
						// ▶|（次へ）
						if theme::icon_button(ui, theme::Icon::Next, false, btn_sz, tr.tip_next)
							.clicked()
						{
							self.transport_next();
						}
						// ■（停止）
						if theme::icon_button(ui, theme::Icon::Stop, false, btn_sz, tr.tip_stop)
							.clicked()
						{
							stop_clicked = true;
						}
					});

					ui.add_space(4.0);

					// 🔀 シャッフル記号（Spotify / YouTube Music 風）
					let shuf_tip = if self.shuffle {
						tr.tip_shuffle_on
					} else {
						tr.tip_shuffle_off
					};
					if theme::icon_button(ui, theme::Icon::Shuffle, self.shuffle, btn_sz, shuf_tip)
						.clicked()
					{
						self.shuffle = !self.shuffle;
						self.persist_settings();
					}

					// 🔁 / 🔁1 リピート記号（No Repeat → Repeat → Repeat One → No Repeat）
					let (rep_icon, rep_active, rep_tip) = match self.repeat {
						RepeatMode::Off => (theme::Icon::Repeat, false, tr.tip_repeat_off),
						RepeatMode::All => (theme::Icon::Repeat, true, tr.tip_repeat_all),
						RepeatMode::One => (theme::Icon::RepeatOne, true, tr.tip_repeat_one),
					};
					if theme::icon_button(ui, rep_icon, rep_active, btn_sz, rep_tip).clicked() {
						self.repeat = self.repeat.next();
						self.set_repeat();
						self.persist_settings();
					}

					ui.add_space(6.0);

					// 🔊/🔇 ミュートボタン + 音量スライダー + %表示
					let muted = self.volume <= 0.001;
					let vol_icon = if muted {
						theme::Icon::VolumeMuted
					} else {
						theme::Icon::VolumeHigh
					};
					if theme::icon_button(ui, vol_icon, muted, egui::vec2(26.0, 24.0), tr.tip_mute)
						.clicked()
					{
						self.toggle_mute();
					}
					let slider_w = (ui.available_width() - 42.0).clamp(64.0, 110.0).floor();
					if theme::legacy_volume_slider(ui, &mut self.volume, slider_w, tr.tip_volume)
						.changed()
					{
						if self.volume > 0.01 {
							self.pre_mute_volume = self.volume;
						}
						self.apply_volume();
						self.persist_settings();
					}
					let pct = (self.volume * 100.0).round() as u32;
					ui.add(
						egui::Label::new(
							egui::RichText::new(format!("{pct:3}%"))
								.monospace()
								.color(theme::palette::TEXT_MUTED),
						)
						.selectable(false),
					);
				});

				ui.add_space(4.0);

				// サムネイル凹枠（96x54）＋ クラシック XMMS 風 LCD 再生情報パネル
				let thumb_outer = egui::vec2(100.0, 58.0);
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
					let (thumb_rect, _) = ui.allocate_exact_size(thumb_outer, egui::Sense::hover());
					let thumb_rect = theme::snap_rect(thumb_rect);
					theme::paint_sunken_bevel(ui.painter(), thumb_rect, theme::palette::LCD_BG);
					let inner = thumb_rect.shrink(2.0);
					if let Some(tex) = &self.thumbnail {
						ui.painter().image(
							tex.id(),
							inner,
							egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
							egui::Color32::WHITE,
						);
					} else {
						paint_pixel_note_placeholder(ui.painter(), inner);
					}

					// 右側: 凹 LCD ウィンドウ（曲名・時刻・インタラクティブ LED シークバー）
					let lcd_w = ui.available_width().max(60.0).floor();
					let line_h = ui.text_style_height(&egui::TextStyle::Body);
					let lcd_h = thumb_outer.y.max((line_h * 2.0 + 26.0).ceil());
					let (lcd_rect, _) =
						ui.allocate_exact_size(egui::vec2(lcd_w, lcd_h), egui::Sense::hover());
					let lcd_rect = theme::snap_rect(lcd_rect);
					theme::paint_sunken_bevel(ui.painter(), lcd_rect, theme::palette::LCD_BG);
					let lcd_inner = lcd_rect.shrink2(egui::vec2(6.0, 4.0));
					let mut lcd_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(lcd_inner)
							.layout(egui::Layout::top_down(egui::Align::LEFT)),
					);
					lcd_ui.set_clip_rect(lcd_inner);
					lcd_ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);
					lcd_ui.add(
						egui::Label::new(
							egui::RichText::new(&self.now).color(theme::palette::LCD_TEXT),
						)
						.truncate(),
					);
					let shown_pos = self.scrub_pos.unwrap_or(self.position);
					lcd_ui.add(
						egui::Label::new(
							egui::RichText::new(format!(
								"{} / {}",
								fmt_clock(shown_pos),
								fmt_clock(self.duration)
							))
							.monospace()
							.color(theme::palette::LCD_GREEN),
						)
						.truncate(),
					);
					let can_seek = self.playback_active && self.backend.is_some();
					if let Some(target_secs) = theme::lcd_seek_bar(
						&mut lcd_ui,
						self.position,
						self.duration,
						&mut self.scrub_pos,
						can_seek,
						tr.tip_seek,
					) {
						self.transport_seek(target_secs);
					}
				});

				ui.add_space(4.0);

				// 最下部: クラシック 2分割 凹ステータスバー
				let status_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).ceil();
				let total_w = ui.available_width().max(80.0).floor();
				let badge_w = 72.0_f32.min(total_w * 0.3).floor();
				let main_w = (total_w - badge_w - 4.0).max(40.0).floor();
				let status_line = self.status_text();
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
					let (left_rect, _) =
						ui.allocate_exact_size(egui::vec2(main_w, status_h), egui::Sense::hover());
					let left_rect = theme::snap_rect(left_rect);
					theme::paint_thin_sunken(ui.painter(), left_rect, theme::palette::BG);
					let left_inner = left_rect.shrink2(egui::vec2(5.0, 2.0));
					let mut left_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(left_inner)
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
					);
					left_ui.set_clip_rect(left_inner);
					left_ui.add(egui::Label::new(&status_line).truncate());

					let (right_rect, _) =
						ui.allocate_exact_size(egui::vec2(badge_w, status_h), egui::Sense::hover());
					let right_rect = theme::snap_rect(right_rect);
					theme::paint_thin_sunken(ui.painter(), right_rect, theme::palette::BG);
					let right_inner = right_rect.shrink2(egui::vec2(4.0, 2.0));
					let mut right_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(right_inner)
							.layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
					);
					right_ui.set_clip_rect(right_inner);
					let mode_tag = if !self.playback_active || self.backend.is_none() {
						"IDLE"
					} else if self.use_native_audio {
						if cfg!(target_os = "linux") {
							"OPUS"
						} else {
							"PCM"
						}
					} else {
						"MPV"
					};
					right_ui.add(
						egui::Label::new(
							egui::RichText::new(mode_tag)
								.monospace()
								.color(theme::palette::TEXT_MUTED),
						)
						.truncate(),
					);
				});
			});
		(play_clicked, stop_clicked)
	}

	fn show_playlist_panel(&mut self, ui: &mut egui::Ui) -> bool {
		let mut play_selected = false;
		let tr = self.tr();
		egui::CentralPanel::default()
			.frame(
				egui::Frame::NONE
					.fill(theme::palette::BG)
					.inner_margin(egui::Margin::symmetric(6, 5)),
			)
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);

				// クラシック Motif/X11 風タイトルストリップ
				let bar_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).ceil();
				let bar_w = ui.available_width().max(80.0).floor();
				let (bar_rect, _) =
					ui.allocate_exact_size(egui::vec2(bar_w, bar_h), egui::Sense::hover());
				let bar_rect = theme::snap_rect(bar_rect);
				theme::paint_raised_bevel(ui.painter(), bar_rect, theme::palette::HEADER_BG);
				let bar_inner = bar_rect.shrink2(egui::vec2(6.0, 2.0));
				let mut bar_ui = ui.new_child(
					egui::UiBuilder::new()
						.max_rect(bar_inner)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
				);
				bar_ui.set_clip_rect(bar_inner);
				bar_ui.add(
					egui::Label::new(
						egui::RichText::new("Eco Music").color(theme::palette::HEADER_FG),
					)
					.truncate(),
				);
				bar_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					let info = if self.tracks.is_empty() {
						tr.header_idle.to_owned()
					} else {
						format!("{}{}", self.tracks.len(), tr.tracks_suffix)
					};
					ui.add(
						egui::Label::new(
							egui::RichText::new(info)
								.monospace()
								.color(theme::palette::HEADER_FG),
						)
						.truncate(),
					);
				});

				// 1段目: 登録済みリスト選択 + 言語切替セレクタ
				let selected_text = self
					.bookmarks
					.get(self.bookmark_sel)
					.map(|b| b.title.clone())
					.unwrap_or_else(|| tr.select_bookmark.into());
				let mut pick = self.bookmark_sel;
				let mut new_lang = self.lang;
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
					ui.add_enabled_ui(!self.busy, |ui| {
						let combo_w = (ui.available_width() - 96.0).clamp(130.0, 340.0).floor();
						let resp = egui::ComboBox::from_id_salt("bookmarks")
							.selected_text(selected_text)
							.width(combo_w)
							.show_ui(ui, |ui| {
								for (i, b) in self.bookmarks.iter().enumerate() {
									ui.selectable_value(&mut pick, i, &b.title);
								}
							})
							.response;
						paint_combo_top_left_bevel(ui.painter(), resp.rect);
					});
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						let lang_resp = egui::ComboBox::from_id_salt("language")
							.selected_text(self.lang.short_code())
							.width(72.0)
							.show_ui(ui, |ui| {
								for l in Lang::ALL {
									ui.selectable_value(&mut new_lang, l, l.native_name());
								}
							})
							.response
							.on_hover_text(tr.tip_language);
						paint_combo_top_left_bevel(ui.painter(), lang_resp.rect);
					});
				});
				if new_lang != self.lang {
					self.lang = new_lang;
					if self.now_is_placeholder {
						self.now = self.lang.strings().now_placeholder.into();
					}
					self.persist_settings();
				}
				if pick != self.bookmark_sel && pick < self.bookmarks.len() {
					self.bookmark_sel = pick;
					self.url = self.bookmarks[pick].url.clone();
					self.load();
				}

				// 凹白ベベル付き URL / ローカルパス入力欄（リンク貼り付けだけで自動再生！）
				let edit_h = (ui.text_style_height(&egui::TextStyle::Body) + 8.0).ceil();
				let edit_w = ui.available_width().max(80.0).floor();
				let (edit_rect, _) =
					ui.allocate_exact_size(egui::vec2(edit_w, edit_h), egui::Sense::hover());
				let edit_rect = theme::snap_rect(edit_rect);
				theme::paint_sunken_bevel(ui.painter(), edit_rect, theme::palette::WELL_BG);
				let edit_inner = edit_rect.shrink2(egui::vec2(4.0, 2.0));
				let mut edit_ui = ui.new_child(
					egui::UiBuilder::new()
						.max_rect(edit_inner)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
				);
				edit_ui.set_clip_rect(edit_inner);
				let prev_len = self.url.len();
				let had_paste_event = edit_ui.input(|i| {
					i.events
						.iter()
						.any(|e| matches!(e, egui::Event::Paste(_)))
				});
				let url_hint = self.tr().url_hint;
				let url_resp = edit_ui.add(
					egui::TextEdit::singleline(&mut self.url)
						.frame(egui::Frame::NONE)
						.hint_text(url_hint)
						.desired_width(edit_inner.width()),
				);
				let pasted_link = url_resp.changed()
					&& (had_paste_event || self.url.len().saturating_sub(prev_len) >= 8)
					&& urls::classify_input(&self.url).is_ok();
				if !self.busy && pasted_link {
					// リンクまたはパスを貼り付けただけで即座に読み込み＆再生する
					self.load_with_autoplay(true);
				} else if !self.busy
					&& url_resp.lost_focus()
					&& edit_ui.input(|i| i.key_pressed(egui::Key::Enter))
				{
					self.load_with_autoplay(true);
				}

				// 操作ボタン行（取得 / ローカル / 登録 / 削除）
				let tr = self.tr();
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
					if ui
						.add_enabled_ui(!self.busy, |ui| theme::bevel_button(ui, tr.btn_load))
						.inner
						.clicked()
					{
						self.load();
					}
					if ui
						.add_enabled_ui(!self.busy, |ui| theme::bevel_button(ui, tr.btn_open_local))
						.inner
						.clicked()
					{
						self.open_local_dialog();
					}
					if theme::bevel_button(ui, tr.btn_save).clicked() {
						self.save();
					}
					if theme::bevel_button(ui, tr.btn_remove).clicked() {
						self.remove();
					}
				});

				// クラシック凹白リストボックス（奇数・偶数ゼブラ＋濃紺選択バー）
				let list_avail = ui.available_size();
				let list_size =
					egui::vec2(list_avail.x.max(40.0).floor(), list_avail.y.max(24.0).floor());
				let (list_rect, _) = ui.allocate_exact_size(list_size, egui::Sense::hover());
				let list_rect = theme::snap_rect(list_rect);
				theme::paint_sunken_bevel(ui.painter(), list_rect, theme::palette::WELL_BG);
				let list_inner = list_rect.shrink(2.0);
				let mut list_ui = ui.new_child(
					egui::UiBuilder::new()
						.max_rect(list_inner)
						.layout(egui::Layout::top_down(egui::Align::LEFT)),
				);
				list_ui.set_clip_rect(list_inner);
				list_ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

				let row_height = (list_ui.text_style_height(&egui::TextStyle::Body) + 4.0).ceil();
				let selected = self.selected;
				egui::ScrollArea::vertical()
					.auto_shrink([false, false])
					.show_rows(&mut list_ui, row_height, self.tracks.len(), |ui, range| {
						let row_w = ui.available_width().max(20.0).floor();
						for i in range {
							let is_selected = selected == Some(i);
							let (row_rect, response) = ui.allocate_exact_size(
								egui::vec2(row_w, row_height),
								egui::Sense::click(),
							);
							if ui.is_rect_visible(row_rect) {
								let r = theme::snap_rect(row_rect);
								let bg = if is_selected {
									theme::palette::SEL_BG
								} else if i % 2 == 1 {
									theme::palette::WELL_ALT
								} else {
									theme::palette::WELL_BG
								};
								let fg = if is_selected {
									theme::palette::SEL_FG
								} else {
									theme::palette::TEXT
								};
								ui.painter().rect_filled(r, egui::CornerRadius::ZERO, bg);
								let galley = egui::WidgetText::from(
									egui::RichText::new(&*self.tracks[i].title).color(fg),
								)
								.into_galley(
									ui,
									Some(egui::TextWrapMode::Truncate),
									(r.width() - 8.0).max(10.0),
									egui::TextStyle::Body,
								);
								let ty = (r.center().y - galley.size().y * 0.5).floor();
								ui.painter()
									.galley(egui::Pos2::new(r.min.x + 4.0, ty), galley, fg);
							}
							if response.clicked() {
								self.selected = Some(i);
							}
							if response.double_clicked() {
								self.selected = Some(i);
								play_selected = true;
							}
						}
					});
			});
		play_selected
	}
}

fn paint_combo_top_left_bevel(p: &egui::Painter, rect: egui::Rect) {
	let r = theme::snap_rect(rect);
	p.rect_filled(
		egui::Rect::from_min_max(r.min, egui::Pos2::new(r.max.x - 1.0, r.min.y + 1.0)),
		egui::CornerRadius::ZERO,
		theme::palette::BEVEL_LIGHT,
	);
	p.rect_filled(
		egui::Rect::from_min_max(r.min, egui::Pos2::new(r.min.x + 1.0, r.max.y - 1.0)),
		egui::CornerRadius::ZERO,
		theme::palette::BEVEL_LIGHT,
	);
}

#[cfg(any(target_os = "macos", windows))]
fn pick_local_via_dialog(title: &str) -> Option<String> {
	rfd::FileDialog::new()
		.set_title(title)
		.add_filter("Audio", &urls::AUDIO_EXTENSIONS)
		.pick_file()
		.map(|path| path.to_string_lossy().into_owned())
}

/// `zenity` または `kdialog` が導入されていればファイル選択ダイアログを開く（ゼロ常駐依存）。
#[cfg(target_os = "linux")]
fn pick_local_via_dialog(title: &str) -> Option<String> {
	if player::find_executable("zenity").is_some()
		&& let Ok(out) = std::process::Command::new("zenity")
			.args([
				"--file-selection",
				"--title",
				title,
				"--file-filter=Audio | *.mp3 *.flac *.ogg *.opus *.m4a *.aac *.wav *.webm *.mkv *.mka *.aiff",
				"--file-filter=All | *",
			])
			.output()
		&& out.status.success()
	{
		let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
		if !s.is_empty() {
			return Some(s);
		}
	}
	if player::find_executable("kdialog").is_some()
		&& let Ok(out) = std::process::Command::new("kdialog")
			.args(["--getopenfilename", ".", "audio/*"])
			.output()
		&& out.status.success()
	{
		let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
		if !s.is_empty() {
			return Some(s);
		}
	}
	None
}

/// サムネイル未読み込み時に 96x54 LCD 枠内へ描画するピクセルアート音符アイコン。
fn paint_pixel_note_placeholder(painter: &egui::Painter, rect: egui::Rect) {
	let cx = rect.center().x.floor();
	let cy = rect.center().y.floor();
	let col = theme::palette::LCD_DIM;
	let px = |x: f32, y: f32, w: f32, h: f32| {
		painter.rect_filled(
			egui::Rect::from_min_size(egui::Pos2::new(cx + x, cy + y), egui::vec2(w, h)),
			egui::CornerRadius::ZERO,
			col,
		);
	};
	px(-8.0, -10.0, 18.0, 4.0);
	px(-8.0, -6.0, 2.0, 14.0);
	px(8.0, -6.0, 2.0, 12.0);
	px(-12.0, 4.0, 6.0, 6.0);
	px(4.0, 2.0, 6.0, 6.0);
}

impl Drop for EcoMusic {
	fn drop(&mut self) {
		self.shutdown();
	}
}

fn config_dir() -> PathBuf {
	#[cfg(target_os = "macos")]
	let config = std::env::home_dir().expect("home directory").join("Library/Application Support");
	#[cfg(windows)]
	let config = std::env::var_os("APPDATA")
		.map(PathBuf::from)
		.filter(|p| p.is_absolute())
		.unwrap_or_else(|| std::env::home_dir().expect("user profile").join("AppData/Roaming"));
	#[cfg(target_os = "linux")]
	let config = std::env::var_os("XDG_CONFIG_HOME")
		.map(PathBuf::from)
		.filter(|p| p.is_absolute())
		.unwrap_or_else(|| {
			PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
		});
	config.join("eco-music")
}

fn playlists_path() -> PathBuf {
	config_dir().join("playlists.json")
}

fn settings_path() -> PathBuf {
	config_dir().join("settings.json")
}

fn fmt_clock(seconds: f64) -> String {
	let total = seconds.max(0.0) as u64;
	format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;

	fn fixture(ctx: egui::Context, track_count: usize) -> EcoMusic {
		let _ = fonts::FontStore::install(&ctx);
		theme::apply_legacy_style(&ctx);
		let (event_tx, events) = mpsc::channel();
		let title = "A very long playlist and track title ".repeat(100);
		EcoMusic {
			ctx,
			wake: Arc::new(|| {}),
			event_tx,
			events,
			lang: Lang::Ja,
			use_native_audio: true,
			backend: None,
			playback_active: false,
			paused: false,
			volume: 0.70,
			pre_mute_volume: 0.70,
			bookmarks: vec![Bookmark {
				title: title.clone(),
				url: "https://www.youtube.com/playlist?list=PLfixture".into(),
			}],
			bookmark_sel: 0,
			url: String::new(),
			tracks: (0..track_count)
				.map(|i| {
					let id = format!("{i:011}");
					Track::new(&id, format!("Track {i}: {title}")).unwrap()
				})
				.collect(),
			loaded_url: String::new(),
			loaded_title: title.clone(),
			shuffle: true,
			repeat: RepeatMode::Off,
			busy: false,
			ready: true,
			autoplay_after_load: false,
			generation: 0,
			cancel: Arc::new(AtomicBool::new(false)),
			extraction_thread: None,
			selected: None,
			now: title.clone(),
			now_is_placeholder: false,
			status: StatusState::Raw(title),
			position: 12.0,
			duration: 345.0,
			scrub_pos: None,
			thumbnail: None,
			thumbnail_key: None,
			thumb_generation: 0,
			thumb_cancel: Arc::new(AtomicBool::new(false)),
			thumb_thread: None,
			error_popup: None,
			exiting: false,
		}
	}

	fn render(app: &mut EcoMusic, size: egui::Vec2, events: Vec<egui::Event>) -> egui::FullOutput {
		let mut output = app.ctx.clone().run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
				events,
				..Default::default()
			},
			|ui| app.show_ui(ui),
		);
		output.textures_delta.clear();
		output
	}

	#[test]
	fn transport_stays_visible_with_empty_and_large_playlists_and_thumbnail() {
		for size in [egui::vec2(460.0, 470.0), egui::vec2(660.0, 610.0)] {
			for count in [0, 5000] {
				for ready in [false, true] {
					for font_size in [13.0, 24.0] {
						for with_thumb in [false, true] {
							let ctx = egui::Context::default();
							ctx.global_style_mut(|style| {
								style.override_font_id = Some(egui::FontId::proportional(font_size));
							});
							let mut app = fixture(ctx, count);
							app.ready = ready;
							if with_thumb {
								let img = egui::ColorImage::filled([160, 90], egui::Color32::DARK_BLUE);
								app.thumbnail = Some(app.ctx.load_texture(
									"thumb",
									img,
									egui::TextureOptions::LINEAR,
								));
							}
							render(&mut app, size, vec![]);
							render(&mut app, size, vec![]);
							let output = render(&mut app, size, vec![]);
							let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
							// 音量 % ラベルが画面内に収まっていること
							let vol_found = output.shapes.iter().any(|shape| {
								if let egui::epaint::Shape::Text(text) = &shape.shape
									&& text.galley.text().contains("70%")
								{
									let bounds = text.galley.rect.translate(text.pos.to_vec2());
									viewport.contains_rect(bounds)
								} else {
									false
								}
							});
							assert!(
								vol_found,
								"volume indicator missing/clipped: {size:?}, {count}, {ready}, {font_size}"
							);
							let track_labels = output
								.shapes
								.iter()
								.filter(|shape| {
									matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text().starts_with("Track "))
								})
								.count();
							if count > 0 {
								assert!(
									(1..50).contains(&track_labels),
									"rows not virtualized: {track_labels}"
								);
							}
						}
					}
				}
			}
		}
	}

	#[test]
	fn clicking_a_virtual_row_selects_it_and_loading_clears_selection() {
		let mut app = fixture(egui::Context::default(), 5000);
		let size = egui::vec2(460.0, 470.0);
		render(&mut app, size, vec![]);
		render(&mut app, size, vec![]);
		let output = render(&mut app, size, vec![]);
		let pos = output
			.shapes
			.iter()
			.find_map(|shape| {
				if let egui::epaint::Shape::Text(text) = &shape.shape
					&& text.galley.text().starts_with("Track 1:")
				{
					return Some(text.pos + egui::vec2(10.0, 5.0));
				}
				None
			})
			.expect("second virtual row is visible");
		for pressed in [true, false] {
			render(
				&mut app,
				size,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert_eq!(app.selected, Some(1));
		app.handle_event(EcoEvent::Loaded {
			token: app.generation,
			url: app.bookmarks[0].url.clone(),
			title: "Replacement".into(),
			tracks: vec![],
			is_single_track: false,
		});
		assert_eq!(app.selected, None);
	}

	#[test]
	fn thumbnail_event_replaces_and_stop_clears_texture() {
		let mut app = fixture(egui::Context::default(), 1);
		let key = "yt:abcdefghijk".to_owned();
		app.thumbnail_key = Some(key.clone());
		app.thumb_generation = 3;
		let img = thumbnail::DecodedImage {
			width: 4,
			height: 2,
			rgba: vec![255; 4 * 2 * 4],
		};
		app.handle_event(EcoEvent::Thumbnail {
			token: 2,
			key: key.clone(),
			image: img.clone(),
		});
		assert!(app.thumbnail.is_none());
		app.handle_event(EcoEvent::Thumbnail {
			token: 3,
			key,
			image: img,
		});
		assert!(app.thumbnail.is_some());
		app.stop_player();
		assert!(app.thumbnail.is_none());
		assert!(app.thumbnail_key.is_none());
		assert!(!app.playback_active);
	}

	#[test]
	fn idle_event_resets_active_state_and_clock() {
		let mut app = fixture(egui::Context::default(), 1);
		app.playback_active = true;
		app.position = 42.0;
		app.duration = 120.0;
		app.thumbnail_key = Some("yt:abcdefghijk".into());
		app.handle_event(EcoEvent::Mpv(json!({"event": "idle"})));
		assert!(!app.playback_active);
		assert_eq!(app.position, 0.0);
		assert_eq!(app.duration, 0.0);
		assert!(app.thumbnail_key.is_none());
	}

	#[test]
	fn language_switch_translates_active_status_immediately() {
		let mut app = fixture(egui::Context::default(), 3);
		app.status = StatusState::Playing;
		app.lang = Lang::Ja;
		assert!(app.status_text().contains("再生中"));
		app.lang = Lang::En;
		assert_eq!(app.status_text(), Lang::En.strings().status_playing_native);
		assert!(!app.status_text().contains("再生中"));
		app.lang = Lang::Ru;
		assert_eq!(app.status_text(), Lang::Ru.strings().status_playing_native);
	}

	#[test]
	fn non_shuffle_selection_starts_at_n_and_advances_to_n_plus_1() {
		let mut app = fixture(egui::Context::default(), 10);
		app.shuffle = false;
		app.selected = Some(4);
		let (order, start_idx) = app.build_queue_order(true);
		assert_eq!(order, (0..10).collect::<Vec<usize>>());
		assert_eq!(start_idx, 4);
		assert_eq!(order[start_idx + 1], 5);
	}

	#[test]
	fn save_rejects_unloaded_url_without_changing_bookmarks() {
		let mut app = fixture(egui::Context::default(), 0);
		app.url = app.bookmarks[0].url.clone();
		app.save();
		assert!(app.error_popup.is_some());
		assert_eq!(app.bookmarks.len(), 1);
		assert_eq!(app.bookmark_sel, 0);
	}

	#[test]
	fn legacy_ui_renders_cleanly_at_1x_and_2x_hidpi() {
		for ppp in [1.0_f32, 2.0_f32] {
			let ctx = egui::Context::default();
			let mut app = fixture(ctx, 0);
			app.repeat = RepeatMode::One;
			app.url =
				"https://www.youtube.com/playlist?list=PLd2vompxjZN-4pTtxQtipcDQ6JHrgZdUu".into();
			app.loaded_title = "A list of my favorite musics".into();
			app.bookmarks = vec![Bookmark {
				title: "A list of my favorite musics".into(),
				url: app.url.clone(),
			}];
			app.tracks = [
				("6Ks9W4VGmbw", "Nimrodel (Medley)"),
				("xPw1HBR9WA8", "Interstellar Overdrive (2017 Remaster)"),
				("0WweQ9WluQY", "夜に駆ける / YOASOBI"),
				("OOYYFc5FnIE", "Привет Мир · 한국어 · 简体中文 · 繁體中文"),
			]
			.into_iter()
			.map(|(id, t)| Track::new(id, t).unwrap())
			.collect();
			app.selected = Some(1);
			app.now = "Nimrodel (Medley) - Camel".into();
			app.position = 185.0;
			app.duration = 556.0;
			app.status = StatusState::Playing;

			let mut renderer = sw_render::SwRenderer::new();
			let logical = egui::vec2(660.0, 610.0);
			let bw = (logical.x * ppp) as usize;
			let bh = (logical.y * ppp) as usize;
			let mut fb = vec![0u32; bw * bh];
			for _ in 0..3 {
				let mut raw = egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical)),
					..Default::default()
				};
				raw.viewports
					.entry(egui::ViewportId::ROOT)
					.or_default()
					.native_pixels_per_point = Some(ppp);
				let mut output = app.ctx.clone().run_ui(raw, |ui| app.show_ui(ui));
				renderer.update_textures(&mut output.textures_delta);
				let prims = app.ctx.tessellate(output.shapes, ppp);
				let clear = app.ctx.global_style().visuals.panel_fill;
				renderer.paint(&mut fb, bw, bh, ppp, clear, &prims);
				renderer.free_textures(&mut output.textures_delta);
			}
			assert!(fb.contains(&0x000A_246A), "navy header/selection at {ppp}x");
			assert!(fb.contains(&0x0014_1B16), "LCD dark background at {ppp}x");
			assert!(fb.contains(&0x004E_E068), "LCD phosphor green at {ppp}x");
			assert!(fb.contains(&0x00FF_FFFF), "white list/bevel at {ppp}x");

			if ppp == 2.0
				&& let Ok(path) = std::env::var("ECO_DUMP_PREVIEW_2X_PPM")
			{
				let mut ppm = format!("P6\n{bw} {bh}\n255\n").into_bytes();
				ppm.reserve(bw * bh * 3);
				for px in &fb {
					ppm.push(((px >> 16) & 0xff) as u8);
					ppm.push(((px >> 8) & 0xff) as u8);
					ppm.push((px & 0xff) as u8);
				}
				std::fs::write(path, ppm).unwrap();
			}
		}
	}

	#[test]
	fn shutdown_cancels_and_joins_extraction() {
		let mut app = fixture(egui::Context::default(), 0);
		let cancel = app.cancel.clone();
		let completed = Arc::new(AtomicBool::new(false));
		let worker_completed = completed.clone();
		app.extraction_thread = Some(std::thread::spawn(move || {
			while !cancel.load(Ordering::SeqCst) {
				std::thread::sleep(Duration::from_millis(1));
			}
			worker_completed.store(true, Ordering::SeqCst);
		}));
		app.shutdown();
		assert!(completed.load(Ordering::SeqCst));
		assert!(app.extraction_thread.is_none());
		app.shutdown();
	}
}
