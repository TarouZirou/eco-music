//! Eco Music UI 層: アプリ状態・再生制御・サムネイル管理・多言語・記号ボタン・音量スライダー。

pub mod display;
pub mod fonts;
pub mod sw_render;
pub mod theme;

use eco_music::EcoEvent;
use eco_music::audio::{self, AudioEngine};
use eco_music::bookmarks::{self, Bookmark};
use eco_music::expr;
use eco_music::extract::{self, PageCursor, Track};
use eco_music::i18n::{Lang, Strings};
#[cfg(unix)]
use eco_music::player::{self, PlayerHandle};
use eco_music::search::SearchRegex;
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
	LoadingMore,
	FetchingAudio,
	#[cfg(unix)]
	StartingPlayer,
	Playing,
	Buffering,
	Paused,
	Stopped,
	TrackError,
	Saved,
	Removed,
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
	next_cursor: Option<PageCursor>,
	total_hint: Option<usize>,
	loading_more: bool,
	load_more_cancel: Arc<AtomicBool>,
	load_more_thread: Option<std::thread::JoinHandle<()>>,
	stick_to_bottom_on_append: bool,
	scroll_to_bottom_once: bool,
	scroll_to_selected_once: bool,
	last_list_scroll_y: f32,
	search_query: String,
	search_case_sensitive: bool,
	search_error: Option<String>,
	filtered_indices: Vec<usize>,
	filter_dirty: bool,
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
	playing_track_key: Option<String>,
	now: String,
	now_is_placeholder: bool,
	status: StatusState,
	position: f64,
	duration: f64,
	scrub_pos: Option<f64>,
	ab_start: Option<f64>,
	ab_end: Option<f64>,
	ab_drag: Option<theme::AbMarker>,
	thumbnail: Option<egui::TextureHandle>,
	thumbnail_key: Option<String>,
	thumb_generation: u64,
	thumb_cancel: Arc<AtomicBool>,
	thumb_thread: Option<std::thread::JoinHandle<()>>,
	error_popup: Option<String>,
	focus_search_next_frame: bool,
	focus_url_next_frame: bool,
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
			next_cursor: None,
			total_hint: None,
			loading_more: false,
			load_more_cancel: Arc::new(AtomicBool::new(false)),
			load_more_thread: None,
			stick_to_bottom_on_append: false,
			scroll_to_bottom_once: false,
			scroll_to_selected_once: false,
			last_list_scroll_y: 0.0,
			search_query: String::new(),
			search_case_sensitive: false,
			search_error: None,
			filtered_indices: Vec::new(),
			filter_dirty: false,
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
			playing_track_key: None,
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
			ab_start: None,
			ab_end: None,
			ab_drag: None,
			thumbnail: None,
			thumbnail_key: None,
			thumb_generation: 0,
			thumb_cancel: Arc::new(AtomicBool::new(false)),
			thumb_thread: None,
			error_popup: None,
			focus_search_next_frame: false,
			focus_url_next_frame: false,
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
			StatusState::LoadingMore => tr.status_loading_more.to_owned(),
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
			StatusState::Saved => tr.status_saved.to_owned(),
			StatusState::Removed => tr.status_removed.to_owned(),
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
		self.load_more_cancel.store(true, Ordering::SeqCst);
		self.thumb_cancel.store(true, Ordering::SeqCst);
		self.stop_player();
		if let Some(thread) = self.extraction_thread.take() {
			let _ = thread.join();
		}
		if let Some(thread) = self.load_more_thread.take() {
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
		self.playing_track_key = None;
		self.scrub_pos = None;
		self.ab_start = None;
		self.ab_end = None;
		self.ab_drag = None;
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
		let parsed = match expr::parse_expr(&self.url) {
			Ok(e) => e,
			Err(_) => {
				self.error_popup = Some(self.tr().err_invalid_input.into());
				return;
			}
		};
		let raw = self.url.clone();
		// 単曲リンク・単一ローカルファイルは自動的に即時再生する
		self.autoplay_after_load = autoplay || parsed.is_single_track();
		self.busy = true;
		self.loading_more = false;
		self.load_more_cancel.store(true, Ordering::SeqCst);
		self.next_cursor = None;
		self.total_hint = None;
		self.stick_to_bottom_on_append = false;
		self.scroll_to_bottom_once = false;
		self.generation += 1;
		let token = self.generation;
		self.status = StatusState::Loading;
		if let Some(thread) = self.extraction_thread.take() {
			let _ = thread.join();
		}
		if let Some(thread) = self.load_more_thread.take() {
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
					next_cursor: loaded.next_cursor,
					total_hint: loaded.total_hint,
				},
				Err(e) => EcoEvent::LoadError(extract_error_code(&e).to_owned()),
			};
			if tx.send(event).is_ok() {
				wake();
			}
		}));
	}

	/// 次の 100 件をバックグラウンドで追加読み込みする。
	fn load_more(&mut self, at_bottom: bool) {
		if self.busy || self.loading_more {
			return;
		}
		let Some(cursor) = self.next_cursor.take() else {
			return;
		};
		self.loading_more = true;
		self.stick_to_bottom_on_append = at_bottom;
		if !self.playback_active {
			self.status = StatusState::LoadingMore;
		}
		if self
			.load_more_thread
			.as_ref()
			.is_some_and(std::thread::JoinHandle::is_finished)
			&& let Some(h) = self.load_more_thread.take()
		{
			let _ = h.join();
		}
		let cancel = Arc::new(AtomicBool::new(false));
		self.load_more_cancel = Arc::clone(&cancel);
		let token = self.generation;
		let tx = self.event_tx.clone();
		let wake = self.wake.clone();
		self.load_more_thread = Some(std::thread::spawn(move || {
			let event = match extract::load_next_page(cursor, &cancel) {
				Ok(page) => EcoEvent::LoadedMore {
					token,
					tracks: page.tracks,
					next_cursor: page.next_cursor,
					total_hint: page.total_hint,
				},
				Err(e) => EcoEvent::LoadMoreError {
					token,
					code: extract_error_code(&e).to_owned(),
				},
			};
			if tx.send(event).is_ok() {
				wake();
			}
		}));
	}

	/// 検索クエリ（PCRE 正規表現）が有効な場合に一致インデックスを再計算する。
	fn ensure_filter_up_to_date(&mut self) {
		if !self.filter_dirty {
			return;
		}
		self.filter_dirty = false;
		self.filtered_indices.clear();
		self.search_error = None;
		let q = self.search_query.trim();
		if q.is_empty() {
			return;
		}
		match SearchRegex::compile(q, self.search_case_sensitive) {
			Ok(re) => {
				for (i, track) in self.tracks.iter().enumerate() {
					if re.is_match(&track.title) {
						self.filtered_indices.push(i);
					}
				}
			}
			Err(err) => {
				self.search_error = Some(err);
			}
		}
	}

	fn is_search_active(&self) -> bool {
		!self.search_query.trim().is_empty()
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
	/// - 検索フィルタ適用中なら一致曲のみを対象に再生する。
	/// - シャッフル OFF 時は元の順序を保持して `start_index` から開始するため、`n` 番目の次は必ず `n + 1` 番目へ進む。
	fn build_queue_order(&mut self, selected: bool) -> (Vec<usize>, usize) {
		self.ensure_filter_up_to_date();
		let pool: Vec<usize> = if self.is_search_active() && self.search_error.is_none() {
			self.filtered_indices.clone()
		} else {
			(0..self.tracks.len()).collect()
		};
		if pool.is_empty() {
			return (Vec::new(), 0);
		}
		let sel_pos = match (selected, self.selected) {
			(true, Some(real_idx)) => pool.iter().position(|&idx| idx == real_idx),
			_ => None,
		};
		if !self.shuffle {
			return (pool, sel_pos.unwrap_or(0));
		}
		let mut rng = rand::rngs::StdRng::seed_from_u64(
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos() as u64)
				.unwrap_or(0),
		);
		let perm = shuffle::ordered_indices(pool.len(), true, sel_pos, &mut rng);
		let order = perm.into_iter().map(|i| pool[i]).collect();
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
		self.playing_track_key = Some(first_key.clone());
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
			engine.set_ab_loop(None);
			engine.load_queue(queue, start_index, self.repeat);
		}
		self.playback_active = true;
		self.paused = false;
		self.scrub_pos = None;
		self.ab_start = None;
		self.ab_end = None;
		self.ab_drag = None;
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
		self.playing_track_key = Some(first_key.clone());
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
		self.ab_start = None;
		self.ab_end = None;
		self.ab_drag = None;
		self.status = StatusState::FetchingAudio;
	}

	fn active_ab_range(&self) -> Option<(f64, f64)> {
		if self.repeat != RepeatMode::AbLoop {
			return None;
		}
		match (self.ab_start, self.ab_end) {
			(Some(a), Some(b)) if b > a + 0.2 => Some((a, b)),
			_ => None,
		}
	}

	fn sync_ab_loop(&self) {
		let range = self.active_ab_range();
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.set_ab_loop(range),
			#[cfg(unix)]
			Some(PlaybackBackend::Mpv { handle, .. }) => self.apply_mpv_ab_loop(handle, range),
			None => {}
		}
	}

	#[cfg(unix)]
	fn apply_mpv_ab_loop(&self, handle: &PlayerHandle, range: Option<(f64, f64)>) {
		match range {
			Some((a, b)) => {
				handle.command(&[json!("set_property"), json!("ab-loop-a"), json!(a)]);
				handle.command(&[json!("set_property"), json!("ab-loop-b"), json!(b)]);
			}
			None => {
				handle.command(&[json!("set_property"), json!("ab-loop-a"), json!("no")]);
				handle.command(&[json!("set_property"), json!("ab-loop-b"), json!("no")]);
			}
		}
	}

	fn apply_ab_change(&mut self) {
		if self.ab_start.is_some()
			&& self.ab_end.is_some()
			&& self.repeat != RepeatMode::AbLoop
		{
			self.repeat = RepeatMode::AbLoop;
			self.set_repeat();
			self.persist_settings();
		}
		self.sync_ab_loop();
		if let Some((a, b)) = self.active_ab_range()
			&& self.position >= b
		{
			self.transport_seek(a);
		}
	}

	fn set_ab_point(&mut self, is_start: bool) {
		if !self.playback_active || self.duration <= 0.5 {
			return;
		}
		let t = self.scrub_pos.unwrap_or(self.position).clamp(0.0, self.duration);
		if is_start {
			if let Some(b) = self.ab_end {
				if t >= b {
					self.ab_start = Some(b);
					self.ab_end = Some((t.max(b + 0.5)).min(self.duration));
				} else {
					self.ab_start = Some(t);
				}
			} else {
				self.ab_start = Some(t);
			}
		} else if let Some(a) = self.ab_start {
			if t <= a {
				self.ab_end = Some((a.max(t + 0.5)).min(self.duration));
				self.ab_start = Some(t.min((a - 0.5).max(0.0)));
			} else {
				self.ab_end = Some(t);
			}
		} else {
			self.ab_end = Some(t);
		}
		self.apply_ab_change();
	}

	fn clear_ab_points(&mut self) {
		self.ab_start = None;
		self.ab_end = None;
		self.ab_drag = None;
		self.sync_ab_loop();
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
			RepeatMode::Off | RepeatMode::AbLoop => ("no", "no"),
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
		self.apply_mpv_ab_loop(handle, self.active_ab_range());
	}

	fn cycle_repeat_mode(&mut self) {
		self.repeat = self.repeat.next();
		if self.repeat == RepeatMode::AbLoop && self.playback_active && self.duration > 0.5 {
			if self.ab_start.is_none() && self.ab_end.is_none() {
				self.ab_start = Some(0.0);
				self.ab_end = Some(self.duration);
			} else if self.ab_start.is_some() && self.ab_end.is_none() {
				self.ab_end = Some(self.duration);
			} else if self.ab_start.is_none() && self.ab_end.is_some_and(|b| b > 0.2) {
				self.ab_start = Some(0.0);
			}
		}
		self.set_repeat();
		self.persist_settings();
	}

	fn set_repeat(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => {
				engine.set_repeat(self.repeat);
				engine.set_ab_loop(self.active_ab_range());
			}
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

	fn transport_prev(&mut self) {
		self.clear_ab_points();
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

	fn transport_next(&mut self) {
		self.clear_ab_points();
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
		} else if !self.playback_active {
			self.status = StatusState::Saved;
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
		} else if !self.playback_active {
			self.status = StatusState::Removed;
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
				next_cursor,
				total_hint,
			} => {
				self.busy = false;
				if token != self.generation {
					return;
				}
				self.loaded_url = url;
				self.loaded_title = title.clone();
				self.bookmark_sel = self
					.bookmarks
					.iter()
					.position(|b| b.url == self.loaded_url)
					.unwrap_or(usize::MAX);
				self.tracks = tracks;
				self.next_cursor = next_cursor;
				self.total_hint = total_hint;
				self.selected = None;
				self.filter_dirty = true;
				self.stick_to_bottom_on_append = false;
				self.scroll_to_bottom_once = false;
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
			EcoEvent::LoadedMore {
				token,
				tracks,
				next_cursor,
				total_hint,
			} => {
				self.loading_more = false;
				if token != self.generation {
					return;
				}
				let added = tracks.len();
				self.tracks.extend(tracks);
				self.next_cursor = next_cursor;
				if total_hint.is_some() {
					self.total_hint = total_hint;
				}
				let should_chain = self.stick_to_bottom_on_append && added > 0;
				if added > 0 {
					self.filter_dirty = true;
					// 一番下まで進んでロードした場合は、とどまらずに新しい最下層へ進め、続きがあれば連続ロードする
					if should_chain {
						self.scroll_to_bottom_once = true;
					}
				}
				self.stick_to_bottom_on_append = false;
				if !self.playback_active {
					self.status = StatusState::Loaded {
						title: self.loaded_title.clone(),
						count: self.tracks.len(),
					};
				}
				if should_chain && self.next_cursor.is_some() {
					self.load_more(true);
				}
				eco_music::trim_heap();
			}
			EcoEvent::LoadMoreError { token, code } => {
				self.loading_more = false;
				self.stick_to_bottom_on_append = false;
				if token != self.generation {
					return;
				}
				if !self.playback_active {
					self.status = match code.as_str() {
						"__NOT_FOUND__" => StatusState::ErrorNotFound,
						"__CANCELLED__" => StatusState::ErrorCancelled,
						"__TIMEOUT__" => StatusState::ErrorTimeout,
						"__INVALID__" => StatusState::ErrorInvalidInput,
						"__FAILED__" => StatusState::ErrorLoadFailed,
						_ => StatusState::Raw(code),
					};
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
							if self.now != title {
								self.ab_start = None;
								self.ab_end = None;
								self.ab_drag = None;
								self.sync_ab_loop();
							}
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
							if self
								.playing_track_key
								.as_deref()
								.is_some_and(|prev| prev != key)
							{
								self.clear_ab_points();
							}
							self.playing_track_key = Some(key.to_owned());
							self.request_thumbnail(key.to_owned(), url.to_owned());
						}
					}
					"path" => {
						if let Some(path) = data.and_then(Value::as_str)
							&& let Some(id) = urls::video_id_from_url(path)
						{
							let id_s = std::str::from_utf8(&id).unwrap_or("");
							let key = format!("yt:{id_s}");
							if self
								.playing_track_key
								.as_deref()
								.is_some_and(|prev| prev != key)
							{
								self.clear_ab_points();
							}
							self.playing_track_key = Some(key.clone());
							if let Some(url) = urls::thumbnail_url(id_s) {
								self.request_thumbnail(key, url);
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
				self.playing_track_key = None;
				self.scrub_pos = None;
				self.ab_start = None;
				self.ab_end = None;
				self.ab_drag = None;
				self.position = 0.0;
				self.duration = 0.0;
				self.clear_thumbnail();
				self.status = StatusState::Stopped;
			}
			_ => {}
		}
	}

	/// グローバルキーボードショートカット（テキスト入力非フォーカス時および Ctrl+F / Ctrl+L / Esc）。
	fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) -> bool {
		let mut play_selected = false;

		if self.error_popup.is_some() {
			if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)) {
				self.error_popup = None;
			}
			return false;
		}

		// Ctrl/Cmd+F で検索欄フォーカス、Ctrl/Cmd+L で URL 入力欄フォーカス
		let (cmd_f, cmd_l) = ctx.input(|i| {
			let cmd = i.modifiers.command || i.modifiers.ctrl;
			(
				cmd && i.key_pressed(egui::Key::F),
				cmd && i.key_pressed(egui::Key::L),
			)
		});
		if cmd_f {
			self.focus_search_next_frame = true;
			return false;
		}
		if cmd_l {
			self.focus_url_next_frame = true;
			return false;
		}

		if ctx.egui_wants_keyboard_input() {
			// フォーカス中のコントロールから Esc で抜けてグローバル操作へ戻せるようにする
			if ctx.input(|i| i.key_pressed(egui::Key::Escape))
				&& let Some(id) = ctx.memory(|m| m.focused())
			{
				ctx.memory_mut(|m| m.surrender_focus(id));
			}
			return false;
		}

		let (space, enter, up, down, left, right, key_m, key_s, key_r, slash, lbrack, rbrack, bslash, shift, alt_or_cmd) =
			ctx.input(|i| {
				(
					i.key_pressed(egui::Key::Space),
					i.key_pressed(egui::Key::Enter),
					i.key_pressed(egui::Key::ArrowUp),
					i.key_pressed(egui::Key::ArrowDown),
					i.key_pressed(egui::Key::ArrowLeft),
					i.key_pressed(egui::Key::ArrowRight),
					i.key_pressed(egui::Key::M),
					i.key_pressed(egui::Key::S),
					i.key_pressed(egui::Key::R),
					i.key_pressed(egui::Key::Slash),
					i.key_pressed(egui::Key::OpenBracket),
					i.key_pressed(egui::Key::CloseBracket),
					i.key_pressed(egui::Key::Backslash),
					i.modifiers.shift,
					i.modifiers.alt || i.modifiers.ctrl || i.modifiers.command,
				)
			});

		if slash {
			self.focus_search_next_frame = true;
			return false;
		}

		if space {
			if self.playback_active && self.backend.is_some() {
				self.transport_toggle_pause();
			} else if self.ready && !self.tracks.is_empty() {
				self.play(self.selected.is_some());
			}
		}

		if up || down {
			self.ensure_filter_up_to_date();
			let search_active = self.is_search_active();
			let visible_len = if search_active {
				if self.search_error.is_some() {
					0
				} else {
					self.filtered_indices.len()
				}
			} else {
				self.tracks.len()
			};
			if visible_len > 0 {
				let cur_vis = self.selected.and_then(|sel| {
					if search_active {
						self.filtered_indices.iter().position(|&idx| idx == sel)
					} else if sel < visible_len {
						Some(sel)
					} else {
						None
					}
				});
				let next_vis = match (cur_vis, down) {
					(None, true) => 0,
					(None, false) => visible_len - 1,
					(Some(v), true) => (v + 1).min(visible_len - 1),
					(Some(v), false) => v.saturating_sub(1),
				};
				self.selected = Some(if search_active {
					self.filtered_indices[next_vis]
				} else {
					next_vis
				});
				self.scroll_to_selected_once = true;
			}
		}

		if enter && self.selected.is_some() && self.ready && !self.tracks.is_empty() {
			play_selected = true;
		}

		if (left || right) && self.playback_active && self.backend.is_some() {
			if alt_or_cmd {
				if left {
					self.transport_prev();
				} else {
					self.transport_next();
				}
			} else if self.duration > 0.5 {
				let step = if shift { 15.0 } else { 5.0 };
				let target = if left {
					self.position - step
				} else {
					self.position + step
				};
				self.transport_seek(target);
			}
		}

		if key_m {
			self.toggle_mute();
		}
		if key_s {
			self.shuffle = !self.shuffle;
			self.persist_settings();
		}
		if key_r {
			self.cycle_repeat_mode();
		}
		if lbrack {
			self.set_ab_point(true);
		}
		if rbrack {
			self.set_ab_point(false);
		}
		if bslash {
			self.clear_ab_points();
		}

		play_selected
	}

	pub fn show_ui(&mut self, ui: &mut egui::Ui) {
		let kb_play_selected = self.handle_keyboard_shortcuts(ui.ctx());
		self.show_error_modal(ui);
		let (play_clicked, stop_clicked) = self.show_playback_panel(ui);
		let play_selected = self.show_playlist_panel(ui) || kb_play_selected;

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
			// 背景スクリムを独立 Area で配置し、背後のクリック透過を完全に遮断する
			let vp = theme::snap_rect(ui.ctx().content_rect());
			egui::Area::new(egui::Id::new("error_modal_scrim"))
				.order(egui::Order::Middle)
				.fixed_pos(vp.min)
				.show(ui.ctx(), |ui| {
					let (rect, _) = ui.allocate_exact_size(vp.size(), egui::Sense::click_and_drag());
					ui.painter().rect_filled(
						rect,
						egui::CornerRadius::ZERO,
						egui::Color32::from_black_alpha(96),
					);
				});
			egui::Window::new(tr.err_title)
				.order(egui::Order::Foreground)
				.title_bar(false)
				.collapsible(false)
				.resizable(false)
				.anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
				.frame(
					egui::Frame::NONE
						.fill(theme::palette::BG)
						.inner_margin(egui::Margin::same(3))
						.stroke(egui::Stroke::new(1.0, theme::palette::BEVEL_DARK)),
				)
				.show(ui.ctx(), |ui| {
					ui.set_min_width(300.0);
					ui.set_max_width(420.0);
					// クラシック Motif 濃紺タイトルバー
					let bar_h = (ui.text_style_height(&egui::TextStyle::Body) + 8.0).ceil();
					let bar_w = ui.available_width().max(260.0).floor();
					let (bar_rect, _) =
						ui.allocate_exact_size(egui::vec2(bar_w, bar_h), egui::Sense::hover());
					theme::paint_raised_bevel(ui.painter(), bar_rect, theme::palette::HEADER_BG);
					let bar_inner = theme::snap_rect(bar_rect).shrink2(egui::vec2(8.0, 2.0));
					let mut bar_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(bar_inner)
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
					);
					bar_ui.add(
						egui::Label::new(
							egui::RichText::new(tr.err_title).color(theme::palette::HEADER_FG),
						)
						.truncate(),
					);

					egui::Frame::NONE
						.inner_margin(egui::Margin::same(10))
						.show(ui, |ui| {
							ui.label(&message);
							ui.add_space(10.0);
							ui.vertical_centered(|ui| {
								let ok_resp = theme::bevel_button(ui, tr.ok);
								if ok_resp.clicked() {
									self.error_popup = None;
								}
							});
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
					.inner_margin(egui::Margin::symmetric(8, 6)),
			)
			.show(ui, |ui| {
				// 上端にクラシック 2px 立体仕切り線
				theme::etched_separator(ui);
				ui.add_space(4.0);

				// トランスポート記号ボタン＋シャッフル/リピート記号＋音量スライダー
				let btn_sz = egui::vec2(30.0, 26.0);
				let pp_sz = egui::vec2(34.0, 26.0);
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

					theme::etched_vseparator(ui, btn_sz.y);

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

					// 🔁 / 🔁1 / 🔁A-B リピート記号（No Repeat → Repeat → Repeat One → A-B Repeat → No Repeat）
					let (rep_icon, rep_active, rep_tip) = match self.repeat {
						RepeatMode::Off => (theme::Icon::Repeat, false, tr.tip_repeat_off),
						RepeatMode::All => (theme::Icon::Repeat, true, tr.tip_repeat_all),
						RepeatMode::One => (theme::Icon::RepeatOne, true, tr.tip_repeat_one),
						RepeatMode::AbLoop => (theme::Icon::RepeatAb, true, tr.tip_repeat_ab),
					};
					if theme::icon_button(ui, rep_icon, rep_active, btn_sz, rep_tip).clicked() {
						self.cycle_repeat_mode();
					}

					theme::etched_vseparator(ui, btn_sz.y);

					// 🔊/🔇 ミュートボタン + 音量スライダー + %表示（行残幅に合わせて伸縮し 460px でも同一行に収める）
					let muted = self.volume <= 0.001;
					let vol_icon = if muted {
						theme::Icon::VolumeMuted
					} else {
						theme::Icon::VolumeHigh
					};
					if theme::icon_button(ui, vol_icon, muted, egui::vec2(28.0, 26.0), tr.tip_mute)
						.clicked()
					{
						self.toggle_mute();
					}
					let pct_w = (ui.text_style_height(&egui::TextStyle::Body) * 2.6).ceil().max(38.0);
					let rem_w = (ui.max_rect().right() - ui.cursor().left() - pct_w - 8.0).floor();
					let slider_w = rem_w.clamp(56.0, 120.0);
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

				ui.add_space(6.0);

				// サムネイル凹枠（108x64）＋ クラシック XMMS 風 LCD 再生情報パネル
				let thumb_outer = egui::vec2(108.0, 64.0);
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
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
					let lcd_h = thumb_outer.y.max((line_h * 2.0 + 40.0).ceil());
					let (lcd_rect, _) =
						ui.allocate_exact_size(egui::vec2(lcd_w, lcd_h), egui::Sense::hover());
					let lcd_rect = theme::snap_rect(lcd_rect);
					theme::paint_sunken_bevel(ui.painter(), lcd_rect, theme::palette::LCD_BG);
					let lcd_inner = lcd_rect.shrink2(egui::vec2(8.0, 5.0));
					let mut lcd_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(lcd_inner)
							.layout(egui::Layout::top_down(egui::Align::LEFT)),
					);
					lcd_ui.set_clip_rect(lcd_inner);
					lcd_ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
					lcd_ui.add(
						egui::Label::new(
							egui::RichText::new(&self.now).color(theme::palette::LCD_TEXT),
						)
						.truncate(),
					);
					let shown_pos = self.scrub_pos.unwrap_or(self.position);
					let can_seek = self.playback_active && self.backend.is_some();
					let mut click_set_a = false;
					let mut click_set_b = false;
					let mut click_clear_ab = false;
					lcd_ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
						ui.add(
							egui::Label::new(
								egui::RichText::new(format!(
									"{} / {}",
									fmt_clock(shown_pos),
									fmt_clock(self.duration)
								))
								.monospace()
								.color(theme::palette::LCD_GREEN),
							)
							.selectable(false),
						);
						if can_seek && self.duration > 0.5 {
							ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
								ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
								if (self.ab_start.is_some() || self.ab_end.is_some())
									&& lcd_ab_chip(ui, "×", theme::palette::LCD_TEXT, false, tr.tip_ab_clear)
										.clicked()
								{
									click_clear_ab = true;
								}
								let b_label = self
									.ab_end
									.map(|t| format!("B {}", fmt_clock(t)))
									.unwrap_or_else(|| "B".to_owned());
								if lcd_ab_chip(
									ui,
									&b_label,
									theme::palette::AB_END,
									self.ab_end.is_some(),
									tr.tip_ab_set_b,
								)
								.clicked()
								{
									click_set_b = true;
								}
								let a_label = self
									.ab_start
									.map(|t| format!("A {}", fmt_clock(t)))
									.unwrap_or_else(|| "A".to_owned());
								if lcd_ab_chip(
									ui,
									&a_label,
									theme::palette::AB_START,
									self.ab_start.is_some(),
									tr.tip_ab_set_a,
								)
								.clicked()
								{
									click_set_a = true;
								}
							});
						}
					});
					if click_clear_ab {
						self.clear_ab_points();
					} else if click_set_a {
						self.set_ab_point(true);
					} else if click_set_b {
						self.set_ab_point(false);
					}
					let seek_res = theme::lcd_seek_bar(
						&mut lcd_ui,
						self.position,
						self.duration,
						&mut self.scrub_pos,
						&mut self.ab_start,
						&mut self.ab_end,
						&mut self.ab_drag,
						can_seek,
						tr.tip_seek,
					);
					if seek_res.ab_changed {
						self.apply_ab_change();
					}
					if let Some(target_secs) = seek_res.seek_to {
						self.transport_seek(target_secs);
					}
				});

				ui.add_space(6.0);

				// 最下部: クラシック 2分割 凹ステータスバー（状態 LED ドット付き）
				let status_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).ceil();
				let total_w = ui.available_width().max(80.0).floor();
				let badge_w = 80.0_f32.min(total_w * 0.3).floor();
				let main_w = (total_w - badge_w - 6.0).max(40.0).floor();
				let status_line = self.status_text();
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
					let (left_rect, _) =
						ui.allocate_exact_size(egui::vec2(main_w, status_h), egui::Sense::hover());
					let left_rect = theme::snap_rect(left_rect);
					theme::paint_thin_sunken(ui.painter(), left_rect, theme::palette::BG);
					let left_inner = left_rect.shrink2(egui::vec2(6.0, 2.0));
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
					// 再生状態を視覚的に示す 5x5 LED インジケータドット（色だけでなく文字も併記）
					let led_col = if !self.playback_active || self.backend.is_none() {
						theme::palette::BEVEL_SHADOW
					} else if self.paused {
						theme::palette::HEADER_BG
					} else {
						theme::palette::PLAYING_ACCENT
					};
					let led_x = right_rect.min.x + 6.0;
					let led_y = (right_rect.center().y - 2.5).floor();
					ui.painter().rect_filled(
						egui::Rect::from_min_size(egui::Pos2::new(led_x, led_y), egui::vec2(5.0, 5.0)),
						egui::CornerRadius::ZERO,
						led_col,
					);
					let right_inner = egui::Rect::from_min_max(
						egui::Pos2::new(right_rect.min.x + 14.0, right_rect.min.y + 2.0),
						egui::Pos2::new(right_rect.max.x - 4.0, right_rect.max.y - 2.0),
					);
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
					.inner_margin(egui::Margin::symmetric(8, 6)),
			)
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);

				// クラシック Motif/X11 風タイトルストリップ
				let bar_h = (ui.text_style_height(&egui::TextStyle::Body) + 8.0).ceil();
				let bar_w = ui.available_width().max(80.0).floor();
				let (bar_rect, _) =
					ui.allocate_exact_size(egui::vec2(bar_w, bar_h), egui::Sense::hover());
				let bar_rect = theme::snap_rect(bar_rect);
				theme::paint_raised_bevel(ui.painter(), bar_rect, theme::palette::HEADER_BG);
				let bar_inner = bar_rect.shrink2(egui::vec2(8.0, 2.0));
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
					} else if let Some(total) = self.total_hint.filter(|&t| t > self.tracks.len()) {
						format!("{}/{}{}", self.tracks.len(), total, tr.tracks_suffix)
					} else if self.next_cursor.is_some() {
						format!("{}+{}", self.tracks.len(), tr.tracks_suffix)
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

				// 1段目: 登録済みリスト選択 + 言語切替セレクタ（長大タイトルでも厳密な最大幅でクリップし言語欄と重ならない）
				let selected_text = self
					.bookmarks
					.get(self.bookmark_sel)
					.map(|b| b.title.clone())
					.unwrap_or_else(|| tr.select_bookmark.into());
				let mut pick = self.bookmark_sel;
				let mut new_lang = self.lang;
				let panel_w = ui.available_width().max(80.0).floor();
				let lang_w = (ui.text_style_height(&egui::TextStyle::Body) * 2.5 + 34.0)
					.ceil()
					.max(66.0);
				let combo_w = (panel_w - lang_w - 6.0).max(100.0).floor();
				let combo_h = (ui.text_style_height(&egui::TextStyle::Body) + 8.0).ceil();
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
					ui.allocate_ui_with_layout(
						egui::vec2(combo_w, combo_h),
						egui::Layout::left_to_right(egui::Align::Center),
						|ui| {
							ui.set_max_width(combo_w);
							ui.add_enabled_ui(!self.busy, |ui| {
								let resp = egui::ComboBox::from_id_salt("bookmarks")
									.selected_text(selected_text)
									.width(combo_w)
									.truncate()
									.show_ui(ui, |ui| {
										for (i, b) in self.bookmarks.iter().enumerate() {
											ui.selectable_value(&mut pick, i, &b.title);
										}
									})
									.response
									.on_hover_cursor(egui::CursorIcon::PointingHand);
								paint_combo_top_left_bevel(ui.painter(), resp.rect);
							});
						},
					);
					ui.allocate_ui_with_layout(
						egui::vec2(lang_w, combo_h),
						egui::Layout::right_to_left(egui::Align::Center),
						|ui| {
							let lang_resp = egui::ComboBox::from_id_salt("language")
								.selected_text(self.lang.short_code())
								.width(lang_w)
								.show_ui(ui, |ui| {
									for l in Lang::ALL {
										ui.selectable_value(&mut new_lang, l, l.native_name());
									}
								})
								.response
								.on_hover_cursor(egui::CursorIcon::PointingHand)
								.on_hover_text(tr.tip_language);
							paint_combo_top_left_bevel(ui.painter(), lang_resp.rect);
						},
					);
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
				let edit_h = (ui.text_style_height(&egui::TextStyle::Body) + 10.0).ceil();
				let edit_w = ui.available_width().max(80.0).floor();
				let (edit_rect, _) =
					ui.allocate_exact_size(egui::vec2(edit_w, edit_h), egui::Sense::hover());
				let edit_rect = theme::snap_rect(edit_rect);
				theme::paint_sunken_bevel(ui.painter(), edit_rect, theme::palette::WELL_BG);
				let edit_inner = edit_rect.shrink2(egui::vec2(6.0, 2.0));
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
				if self.focus_url_next_frame {
					self.focus_url_next_frame = false;
					url_resp.request_focus();
				}
				if url_resp.has_focus() {
					theme::paint_focus_rect(ui.painter(), edit_rect.shrink(2.0), theme::palette::FOCUS_RING);
				}
				let pasted_link = url_resp.changed()
					&& (had_paste_event || self.url.len().saturating_sub(prev_len) >= 8)
					&& expr::parse_expr(&self.url)
						.is_ok_and(|e| !e.is_compound() || prev_len == 0);
				if !self.busy && pasted_link {
					// リンクまたはパスを貼り付けただけで即座に読み込み＆再生する
					self.load_with_autoplay(true);
				} else if !self.busy
					&& url_resp.lost_focus()
					&& edit_ui.input(|i| i.key_pressed(egui::Key::Enter))
				{
					self.load_with_autoplay(true);
				}

				// 操作ボタン行（取得 / ローカル / 登録 / 削除 — 無効状態を明確化）
				let tr = self.tr();
				let can_save = !self.busy && !self.loaded_url.is_empty();
				let can_remove = !self.busy && self.bookmark_sel < self.bookmarks.len();
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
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
					theme::etched_vseparator(ui, 26.0);
					if ui
						.add_enabled_ui(can_save, |ui| theme::bevel_button(ui, tr.btn_save))
						.inner
						.clicked()
					{
						self.save();
					}
					if ui
						.add_enabled_ui(can_remove, |ui| theme::bevel_button(ui, tr.btn_remove))
						.inner
						.clicked()
					{
						self.remove();
					}
				});

				// 検索バー（PCRE 正規表現 + 大文字小文字切替 Aa + クリア × + 凹バッジ一致件数）
				self.ensure_filter_up_to_date();
				let tr = self.tr();
				let line_h_s = ui.text_style_height(&egui::TextStyle::Body);
				let search_h = (line_h_s + 8.0).ceil().max(26.0);
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(5.0, 0.0);
					let has_query = !self.search_query.is_empty();
					let has_more_btn = has_query && self.next_cursor.is_some() && !self.loading_more;
					let aa_w = (line_h_s * 1.9).ceil().max(28.0);
					let clear_w = (line_h_s + 20.0).ceil().max(32.0);
					let more_w = (line_h_s * 3.0 + 20.0).ceil().max(52.0);
					let badge_w = (line_h_s * 4.4).ceil().max(64.0);
					let right_reserved = aa_w
						+ badge_w
						+ 12.0
						+ if has_query { clear_w + 5.0 } else { 0.0 }
						+ if has_more_btn { more_w + 5.0 } else { 0.0 };
					let box_w = (panel_w - right_reserved).max(60.0).floor();
					let (s_rect, _) =
						ui.allocate_exact_size(egui::vec2(box_w, search_h), egui::Sense::hover());
					let s_rect = theme::snap_rect(s_rect);
					let s_fill = if self.search_error.is_some() {
						egui::Color32::from_rgb(0xFF, 0xEC, 0xEC)
					} else {
						theme::palette::WELL_BG
					};
					theme::paint_sunken_bevel(ui.painter(), s_rect, s_fill);
					let s_inner = s_rect.shrink2(egui::vec2(6.0, 2.0));
					let mut s_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(s_inner)
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
					);
					s_ui.set_clip_rect(s_inner);
					let s_resp = s_ui.add(
						egui::TextEdit::singleline(&mut self.search_query)
							.frame(egui::Frame::NONE)
							.hint_text(tr.search_hint)
							.desired_width(s_inner.width()),
					);
					if self.focus_search_next_frame {
						self.focus_search_next_frame = false;
						s_resp.request_focus();
					}
					if s_resp.has_focus() {
						theme::paint_focus_rect(ui.painter(), s_rect.shrink(2.0), theme::palette::FOCUS_RING);
					}
					if s_resp.changed() {
						self.filter_dirty = true;
					}

					// 大文字・小文字区別トグル（Aa）
					let (aa_rect, aa_resp) = ui.allocate_exact_size(
						egui::vec2(aa_w, search_h),
						egui::Sense::click(),
					);
					let aa_resp = aa_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
					let aa_sunken = self.search_case_sensitive || aa_resp.is_pointer_button_down_on();
					let aa_fill = if self.search_case_sensitive {
						theme::palette::BEVEL_INNER_LIGHT
					} else if aa_resp.hovered() {
						theme::palette::BG_HOVER
					} else {
						theme::palette::BG
					};
					if aa_sunken {
						theme::paint_sunken_bevel(ui.painter(), aa_rect, aa_fill);
					} else {
						theme::paint_raised_bevel(ui.painter(), aa_rect, aa_fill);
					}
					let aa_col = if self.search_case_sensitive {
						theme::palette::HEADER_BG
					} else {
						theme::palette::TEXT
					};
					let aa_galley = egui::WidgetText::from(
						egui::RichText::new("Aa").monospace().color(aa_col),
					)
					.into_galley(
						ui,
						Some(egui::TextWrapMode::Extend),
						f32::INFINITY,
						egui::TextStyle::Button,
					);
					let ar = theme::snap_rect(aa_rect);
					let shift = if aa_sunken { 1.0 } else { 0.0 };
					ui.painter().galley(
						egui::Pos2::new(
							(ar.center().x - aa_galley.size().x * 0.5).floor() + shift,
							(ar.center().y - aa_galley.size().y * 0.5).floor() + shift,
						),
						aa_galley,
						aa_col,
					);
					if aa_resp.has_focus() {
						theme::paint_focus_rect(ui.painter(), ar.shrink(3.0), theme::palette::FOCUS_RING);
					}
					if aa_resp.on_hover_text(tr.tip_case_sensitive).clicked() {
						self.search_case_sensitive = !self.search_case_sensitive;
						self.filter_dirty = true;
					}

					if has_query
						&& theme::bevel_button(ui, "×")
							.on_hover_text(tr.tip_clear_search)
							.clicked()
					{
						self.search_query.clear();
						self.filter_dirty = true;
					}

					if has_more_btn && theme::bevel_button(ui, "+100").clicked() {
						self.load_more(false);
					}

					// 一致件数または PCRE 構文エラー表示（凹セルで右端整列）
					let meta_w = ui.available_width().clamp(36.0, badge_w + 24.0).floor();
					let (meta_rect, meta_resp) = ui.allocate_exact_size(
						egui::vec2(meta_w, search_h),
						egui::Sense::hover(),
					);
					let meta_rect = theme::snap_rect(meta_rect);
					theme::paint_thin_sunken(ui.painter(), meta_rect, theme::palette::BG);
					let meta_inner = meta_rect.shrink2(egui::vec2(4.0, 2.0));
					let mut meta_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(meta_inner)
							.layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
					);
					meta_ui.set_clip_rect(meta_inner);
					if let Some(err) = &self.search_error {
						meta_ui.add(
							egui::Label::new(
								egui::RichText::new("ERR")
									.monospace()
									.color(theme::palette::TEXT_ERROR),
							)
							.selectable(false),
						);
						meta_resp.on_hover_text(err);
					} else if self.is_search_active() {
						meta_ui.add(
							egui::Label::new(
								egui::RichText::new(format!(
									"{}/{}",
									self.filtered_indices.len(),
									self.tracks.len()
								))
								.monospace()
								.color(theme::palette::TEXT_MUTED),
							)
							.selectable(false)
							.truncate(),
						);
					} else {
						meta_ui.add(
							egui::Label::new(
								egui::RichText::new("PCRE")
									.monospace()
									.color(theme::palette::TEXT_MUTED),
							)
							.selectable(false),
						);
					}
				});

				// クラシック凹白リストボックス（奇数・偶数ゼブラ＋再生中インジケータ＋ホバー＋空状態ガイド＋自動+100件ロード）
				self.ensure_filter_up_to_date();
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

				let row_height = (list_ui.text_style_height(&egui::TextStyle::Body) + 7.0)
					.ceil()
					.max(24.0);
				let search_active = self.is_search_active();
				let visible_len = if search_active {
					if self.search_error.is_some() {
						0
					} else {
						self.filtered_indices.len()
					}
				} else {
					self.tracks.len()
				};
				let total_rows = visible_len + usize::from(self.loading_more);

				if total_rows == 0 {
					// 空状態／読み込み中／検索0件の明確なガイダンス表示
					let tr = self.tr();
					let pad_top = ((list_inner.height() - 96.0) * 0.42).max(12.0).floor();
					list_ui.add_space(pad_top);
					list_ui.vertical_centered(|ui| {
						ui.spacing_mut().item_spacing = egui::vec2(6.0, 8.0);
						if self.busy {
							ui.label(
								egui::RichText::new(tr.status_loading)
									.color(theme::palette::TEXT_MUTED),
							);
						} else if search_active && self.search_error.is_none() {
							ui.label(
								egui::RichText::new(tr.empty_search_hint)
									.color(theme::palette::TEXT_MUTED),
							);
							if theme::bevel_button(ui, tr.tip_clear_search).clicked() {
								self.search_query.clear();
								self.filter_dirty = true;
							}
						} else if let Some(err) = &self.search_error {
							ui.label(
								egui::RichText::new(err).color(theme::palette::TEXT_ERROR),
							);
						} else {
							let (icon_r, _) =
								ui.allocate_exact_size(egui::vec2(40.0, 32.0), egui::Sense::hover());
							paint_pixel_note_placeholder(ui.painter(), icon_r);
							ui.label(
								egui::RichText::new(tr.empty_tracks_hint)
									.color(theme::palette::TEXT_MUTED),
							);
							if theme::bevel_button(ui, tr.btn_open_local).clicked() {
								self.open_local_dialog();
							}
						}
					});
					return;
				}

				let mut scroll_area = egui::ScrollArea::vertical().auto_shrink([false, false]);
				let mut jumped_to_bottom = false;
				if self.scroll_to_bottom_once {
					self.scroll_to_bottom_once = false;
					self.scroll_to_selected_once = false;
					let max_y = (total_rows as f32 * row_height - list_inner.height()).max(0.0);
					scroll_area = scroll_area.vertical_scroll_offset(max_y);
					jumped_to_bottom = true;
				} else if self.scroll_to_selected_once {
					self.scroll_to_selected_once = false;
					if let Some(sel) = self.selected {
						let vis_pos = if search_active {
							self.filtered_indices.iter().position(|&idx| idx == sel)
						} else if sel < visible_len {
							Some(sel)
						} else {
							None
						};
						if let Some(vis_i) = vis_pos {
							let row_top = vis_i as f32 * row_height;
							let row_bot = row_top + row_height;
							let vh = list_inner.height().max(row_height);
							if row_top < self.last_list_scroll_y {
								scroll_area = scroll_area.vertical_scroll_offset(row_top);
							} else if row_bot > self.last_list_scroll_y + vh {
								scroll_area =
									scroll_area.vertical_scroll_offset((row_bot - vh).max(0.0));
							}
						}
					}
				}

				let selected = self.selected;
				let mut last_visible_row = 0usize;
				let loading_label = self.tr().status_loading_more;
				let show_playing = self.playback_active && !self.now_is_placeholder;
				let idx_col_w = if self.tracks.len() >= 1000 {
					44.0
				} else if self.tracks.len() >= 100 {
					36.0
				} else {
					28.0
				};
				let scroll_out = scroll_area.show_rows(
					&mut list_ui,
					row_height,
					total_rows,
					|ui, range| {
						last_visible_row = range.end;
						let row_w = ui.available_width().max(20.0).floor();
						for vis_i in range {
							if vis_i >= visible_len {
								// 追加ロード中プレースホルダ行
								let (row_rect, _) = ui.allocate_exact_size(
									egui::vec2(row_w, row_height),
									egui::Sense::hover(),
								);
								if ui.is_rect_visible(row_rect) {
									let r = theme::snap_rect(row_rect);
									ui.painter().rect_filled(
										r,
										egui::CornerRadius::ZERO,
										theme::palette::WELL_ALT,
									);
									let galley = egui::WidgetText::from(
										egui::RichText::new(loading_label)
											.color(theme::palette::TEXT_MUTED),
									)
									.into_galley(
										ui,
										Some(egui::TextWrapMode::Truncate),
										(r.width() - 12.0).max(10.0),
										egui::TextStyle::Body,
									);
									let ty = (r.center().y - galley.size().y * 0.5).floor();
									ui.painter().galley(
										egui::Pos2::new(r.min.x + 8.0, ty),
										galley,
										theme::palette::TEXT_MUTED,
									);
								}
								continue;
							}
							let real_i = if search_active {
								self.filtered_indices[vis_i]
							} else {
								vis_i
							};
							let is_selected = selected == Some(real_i);
							let track_title = self.tracks[real_i].title.as_ref();
							let is_playing_row = show_playing
								&& if let Some(pk) = &self.playing_track_key {
									self.tracks[real_i].key() == *pk
								} else {
									self.now == track_title
										|| (self.now.starts_with(track_title)
											&& self.now[track_title.len()..].starts_with(" - "))
								};
							let (row_rect, response) = ui.allocate_exact_size(
								egui::vec2(row_w, row_height),
								egui::Sense::click(),
							);
							let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
							if ui.is_rect_visible(row_rect) {
								let r = theme::snap_rect(row_rect);
								let bg = if is_selected {
									theme::palette::SEL_BG
								} else if is_playing_row {
									theme::palette::WELL_PLAYING
								} else if response.hovered() {
									theme::palette::WELL_HOVER
								} else if vis_i % 2 == 1 {
									theme::palette::WELL_ALT
								} else {
									theme::palette::WELL_BG
								};
								let fg = if is_selected {
									theme::palette::SEL_FG
								} else {
									theme::palette::TEXT
								};
								let idx_fg = if is_selected {
									theme::palette::SEL_FG
								} else if is_playing_row {
									theme::palette::PLAYING_ACCENT
								} else {
									theme::palette::TEXT_MUTED
								};
								ui.painter().rect_filled(r, egui::CornerRadius::ZERO, bg);

								// 再生中の曲には左端 3px アクセントバーを表示（色だけに頼らない識別）
								if is_playing_row {
									let bar_col = if is_selected {
										theme::palette::LCD_GREEN
									} else {
										theme::palette::PLAYING_ACCENT
									};
									ui.painter().rect_filled(
										egui::Rect::from_min_max(
											r.min,
											egui::Pos2::new(r.min.x + 3.0, r.max.y),
										),
										egui::CornerRadius::ZERO,
										bar_col,
									);
								}

								// 左カラム: 再生中記号または等幅トラック番号
								let idx_text = if is_playing_row {
									if self.paused {
										"||".to_owned()
									} else {
										">".to_owned()
									}
								} else {
									format!("{}", real_i + 1)
								};
								let idx_galley = egui::WidgetText::from(
									egui::RichText::new(idx_text).monospace().color(idx_fg),
								)
								.into_galley(
									ui,
									Some(egui::TextWrapMode::Extend),
									idx_col_w,
									egui::TextStyle::Body,
								);
								let idx_x = (r.min.x + idx_col_w - idx_galley.size().x).floor().max(r.min.x + 4.0);
								let idx_y = (r.center().y - idx_galley.size().y * 0.5).floor();
								ui.painter()
									.galley(egui::Pos2::new(idx_x, idx_y), idx_galley, idx_fg);

								// 曲タイトル本文（先頭からそのまま描画）
								let title_x = r.min.x + idx_col_w + 8.0;
								let title_max_w = (r.max.x - title_x - 6.0).max(10.0);
								let galley = egui::WidgetText::from(
									egui::RichText::new(track_title).color(fg),
								)
								.into_galley(
									ui,
									Some(egui::TextWrapMode::Truncate),
									title_max_w,
									egui::TextStyle::Body,
								);
								let ty = (r.center().y - galley.size().y * 0.5).floor();
								ui.painter()
									.galley(egui::Pos2::new(title_x, ty), galley, fg);

								if response.has_focus() {
									let ring_col = if is_selected {
										theme::palette::SEL_FG
									} else {
										theme::palette::FOCUS_RING
									};
									theme::paint_focus_rect(ui.painter(), r.shrink(1.0), ring_col);
								}
							}
							if response.clicked() {
								self.selected = Some(real_i);
							}
							if response.double_clicked() {
								self.selected = Some(real_i);
								play_selected = true;
							}
						}
					},
				);

				// 下部到達時の自動 +100 件ロード判定（一番下まで進んでロード時は新最下層へ進み連続ロード）
				let viewport_h = scroll_out.inner_rect.height();
				let content_h = (visible_len as f32) * row_height;
				let offset_y = scroll_out.state.offset.y;
				self.last_list_scroll_y = offset_y;
				let at_very_bottom =
					content_h > viewport_h && (offset_y + viewport_h >= content_h - row_height * 1.5);

				let near_bottom = !search_active
					&& visible_len > 0
					&& (last_visible_row + 5 >= visible_len
						|| (content_h > viewport_h
							&& offset_y + viewport_h >= content_h - row_height * 4.0));

				// ユーザーが上へスクロールしたら最下層追従・連続ロードを解除
				if self.loading_more
					&& content_h > viewport_h
					&& offset_y + viewport_h < content_h - row_height * 3.0
				{
					self.stick_to_bottom_on_append = false;
				}
				if self.next_cursor.is_some()
					&& !self.loading_more
					&& !self.busy
					&& near_bottom
					&& !jumped_to_bottom
				{
					self.load_more(at_very_bottom);
				}
			});
		play_selected
	}
}

fn extract_error_code(e: &extract::ExtractError) -> &'static str {
	match e {
		extract::ExtractError::NotFound => "__NOT_FOUND__",
		extract::ExtractError::Cancelled => "__CANCELLED__",
		extract::ExtractError::Timeout => "__TIMEOUT__",
		extract::ExtractError::Invalid(_) => "__INVALID__",
		extract::ExtractError::Failed(_) => "__FAILED__",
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

/// LCD 時刻行右端に配置する超コンパクトな赤 A / 青 B / × チップボタン（フォーカス枠・ホバーカーソル対応）。
fn lcd_ab_chip(
	ui: &mut egui::Ui,
	label: &str,
	color: egui::Color32,
	active: bool,
	tip: &str,
) -> egui::Response {
	let galley = egui::WidgetText::from(
		egui::RichText::new(label).monospace().size(11.0).color(color),
	)
	.into_galley(
		ui,
		Some(egui::TextWrapMode::Extend),
		f32::INFINITY,
		egui::TextStyle::Small,
	);
	let desired = egui::vec2((galley.size().x + 8.0).ceil(), (galley.size().y + 4.0).ceil());
	let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
	let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
	if ui.is_rect_visible(rect) {
		let r = theme::snap_rect(rect);
		let bg = if resp.hovered() || active {
			theme::palette::LCD_DIM
		} else {
			theme::palette::LCD_BG
		};
		ui.painter()
			.rect_filled(r, egui::CornerRadius::ZERO, bg);
		ui.painter().rect_stroke(
			r,
			egui::CornerRadius::ZERO,
			egui::Stroke::new(1.0, color),
			egui::StrokeKind::Inside,
		);
		let pos = egui::Pos2::new(
			(r.center().x - galley.size().x * 0.5).floor(),
			(r.center().y - galley.size().y * 0.5).floor(),
		);
		ui.painter().galley(pos, galley, color);
		if resp.has_focus() {
			theme::paint_focus_rect(ui.painter(), r.shrink(1.0), theme::palette::FOCUS_RING_ON_DARK);
		}
	}
	resp.on_hover_text(tip)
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

/// サムネイル未読み込み時に LCD 枠内または空状態へ描画するピクセルアート音符アイコン。
fn paint_pixel_note_placeholder(painter: &egui::Painter, rect: egui::Rect) {
	let cx = rect.center().x.floor();
	let cy = rect.center().y.floor();
	let col = theme::palette::LCD_ICON_IDLE;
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
			next_cursor: None,
			total_hint: None,
			loading_more: false,
			load_more_cancel: Arc::new(AtomicBool::new(false)),
			load_more_thread: None,
			stick_to_bottom_on_append: false,
			scroll_to_bottom_once: false,
			scroll_to_selected_once: false,
			last_list_scroll_y: 0.0,
			search_query: String::new(),
			search_case_sensitive: false,
			search_error: None,
			filtered_indices: Vec::new(),
			filter_dirty: false,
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
			playing_track_key: None,
			now: title.clone(),
			now_is_placeholder: false,
			status: StatusState::Raw(title),
			position: 12.0,
			duration: 345.0,
			scrub_pos: None,
			ab_start: None,
			ab_end: None,
			ab_drag: None,
			thumbnail: None,
			thumbnail_key: None,
			thumb_generation: 0,
			thumb_cancel: Arc::new(AtomicBool::new(false)),
			thumb_thread: None,
			error_popup: None,
			focus_search_next_frame: false,
			focus_url_next_frame: false,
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
			next_cursor: None,
			total_hint: Some(0),
		});
		assert_eq!(app.selected, None);
	}

	#[test]
	fn loaded_more_advances_to_new_bottom_and_chains_next_load() {
		let mut app = fixture(egui::Context::default(), 100);
		app.stick_to_bottom_on_append = true;
		app.loading_more = true;
		let extra: Vec<Track> = (100..200)
			.map(|i| Track::new(&format!("{i:011}"), format!("Track {i}")).unwrap())
			.collect();
		let remaining: Vec<Track> = (200..250)
			.map(|i| Track::new(&format!("{i:011}"), format!("Track {i}")).unwrap())
			.collect();
		app.handle_event(EcoEvent::LoadedMore {
			token: app.generation,
			tracks: extra,
			next_cursor: Some(PageCursor::Buffered { remaining }),
			total_hint: Some(250),
		});
		assert_eq!(app.tracks.len(), 200);
		assert!(app.scroll_to_bottom_once);
		// 最下層から進んだ際は、続きがあれば自動的に次のロードも連鎖開始する
		assert!(app.loading_more);
		assert!(app.stick_to_bottom_on_append);
		app.shutdown();
	}

	#[test]
	fn ab_loop_points_enable_ab_repeat_and_normalize_order() {
		let mut app = fixture(egui::Context::default(), 2);
		app.playback_active = true;
		app.duration = 200.0;
		app.position = 80.0;
		app.set_ab_point(true); // A = 80
		assert_eq!(app.ab_start, Some(80.0));
		assert_eq!(app.ab_end, None);
		app.position = 40.0;
		app.set_ab_point(false); // B = 40 < A -> 自動入替で A = 40, B = 80
		assert_eq!(app.ab_start, Some(40.0));
		assert_eq!(app.ab_end, Some(80.0));
		assert_eq!(app.repeat, RepeatMode::AbLoop);
		assert_eq!(app.active_ab_range(), Some((40.0, 80.0)));
		app.clear_ab_points();
		assert_eq!(app.active_ab_range(), None);
	}

	#[test]
	fn pcre_search_filters_tracks_and_builds_filtered_queue() {
		let mut app = fixture(egui::Context::default(), 0);
		app.tracks = [
			("11111111111", "Steve Reich - Four Organs"),
			("22222222222", "Steve Reich - Four Organs (Live)"),
			("33333333333", "Camel - Nimrodel"),
		]
		.into_iter()
		.map(|(id, t)| Track::new(id, t).unwrap())
		.collect();
		app.shuffle = false;
		app.search_query = r"^(?!.*Live).*Organs|Camel".into();
		app.filter_dirty = true;
		app.ensure_filter_up_to_date();
		assert!(app.search_error.is_none());
		assert_eq!(app.filtered_indices, vec![0, 2]);
		let (order, start) = app.build_queue_order(false);
		assert_eq!(order, vec![0, 2]);
		assert_eq!(start, 0);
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
			app.repeat = RepeatMode::AbLoop;
			app.ab_start = Some(95.0);
			app.ab_end = Some(360.0);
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
	fn keyboard_shortcuts_toggle_modes_navigate_tracks_and_dismiss_modal() {
		let mut app = fixture(egui::Context::default(), 5);
		let size = egui::vec2(660.0, 610.0);
		let key = |k: egui::Key| egui::Event::Key {
			key: k,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};

		// Escape closes error modal
		app.error_popup = Some("Test error".into());
		render(&mut app, size, vec![key(egui::Key::Escape)]);
		assert!(app.error_popup.is_none());

		// ArrowDown / ArrowUp selects tracks
		render(&mut app, size, vec![key(egui::Key::ArrowDown)]);
		assert_eq!(app.selected, Some(0));
		render(&mut app, size, vec![key(egui::Key::ArrowDown)]);
		assert_eq!(app.selected, Some(1));
		render(&mut app, size, vec![key(egui::Key::ArrowUp)]);
		assert_eq!(app.selected, Some(0));

		// M toggles mute, S toggles shuffle, R cycles repeat
		let prev_vol = app.volume;
		render(&mut app, size, vec![key(egui::Key::M)]);
		assert!(app.volume < 0.01);
		render(&mut app, size, vec![key(egui::Key::M)]);
		assert!((app.volume - prev_vol).abs() < 0.01);

		let prev_shuf = app.shuffle;
		render(&mut app, size, vec![key(egui::Key::S)]);
		assert_eq!(app.shuffle, !prev_shuf);

		assert_eq!(app.repeat, RepeatMode::Off);
		render(&mut app, size, vec![key(egui::Key::R)]);
		assert_eq!(app.repeat, RepeatMode::All);
	}

	#[test]
	fn playtest_regressions_modal_focus_scroll_bookmark_prefix_ab_and_layout() {
		let dump_dir = std::env::var_os("ECO_DUMP_PLAYTEST_DIR").map(PathBuf::from);
		if let Some(d) = &dump_dir {
			let _ = std::fs::create_dir_all(d);
		}
		let dump_ppm = |app: &mut EcoMusic, size: egui::Vec2, name: &str| -> egui::FullOutput {
			let ppp = 2.0_f32;
			let bw = (size.x * ppp) as usize;
			let bh = (size.y * ppp) as usize;
			let mut fb = vec![0u32; bw * bh];
			let mut renderer = sw_render::SwRenderer::new();
			let mut last_out = None;
			for _ in 0..3 {
				let mut raw = egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
					..Default::default()
				};
				raw.viewports
					.entry(egui::ViewportId::ROOT)
					.or_default()
					.native_pixels_per_point = Some(ppp);
				let mut output = app.ctx.clone().run_ui(raw, |ui| app.show_ui(ui));
				renderer.update_textures(&mut output.textures_delta);
				let prims = app.ctx.tessellate(output.shapes.clone(), ppp);
				let clear = app.ctx.global_style().visuals.panel_fill;
				renderer.paint(&mut fb, bw, bh, ppp, clear, &prims);
				renderer.free_textures(&mut output.textures_delta);
				last_out = Some(output);
			}
			if let Some(d) = &dump_dir {
				let mut ppm = format!("P6\n{bw} {bh}\n255\n").into_bytes();
				ppm.reserve(bw * bh * 3);
				for px in &fb {
					ppm.push(((px >> 16) & 0xff) as u8);
					ppm.push(((px >> 8) & 0xff) as u8);
					ppm.push((px & 0xff) as u8);
				}
				std::fs::write(d.join(name), ppm).unwrap();
			}
			last_out.unwrap()
		};

		let key = |k: egui::Key| egui::Event::Key {
			key: k,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};

		// 1. Error modal scrim blocks background click-through
		{
			let mut app = fixture(egui::Context::default(), 20);
			let size = egui::vec2(460.0, 470.0);
			render(&mut app, size, vec![]);
			let out = render(&mut app, size, vec![]);
			let row_pos = out
				.shapes
				.iter()
				.find_map(|s| {
					if let egui::epaint::Shape::Text(t) = &s.shape
						&& t.galley.text().starts_with("Track 0:")
					{
						Some(t.pos + egui::vec2(10.0, 4.0))
					} else {
						None
					}
				})
				.unwrap();
			app.error_popup = Some(app.tr().err_invalid_input.into());
			dump_ppm(&mut app, size, "ui_error_modal_460x470.ppm");
			for pressed in [true, false] {
				render(
					&mut app,
					size,
					vec![
						egui::Event::PointerMoved(row_pos),
						egui::Event::PointerButton {
							pos: row_pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				);
			}
			assert_eq!(app.selected, None, "click must not leak through error modal scrim");
		}

		// 2. Keyboard ArrowDown smoothly scrolls track list to keep selection visible
		{
			let mut app = fixture(egui::Context::default(), 200);
			let size = egui::vec2(460.0, 470.0);
			render(&mut app, size, vec![]);
			for _ in 0..40 {
				render(&mut app, size, vec![key(egui::Key::ArrowDown)]);
			}
			let out = render(&mut app, size, vec![]);
			let track39_visible = out.shapes.iter().any(|s| {
				matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text().starts_with("Track 39:"))
			});
			assert_eq!(app.selected, Some(39));
			assert!(track39_visible, "selected row 39 must be scrolled into view");
		}

		// 3. Loading a different URL clears stale bookmark selection
		{
			let mut app = fixture(egui::Context::default(), 2);
			app.bookmark_sel = 0;
			app.handle_event(EcoEvent::Loaded {
				token: app.generation,
				url: "https://www.youtube.com/playlist?list=PLdifferent123".into(),
				title: "Completely Different List".into(),
				tracks: vec![Track::new("11111111111", "Other").unwrap()],
				is_single_track: false,
				next_cursor: None,
				total_hint: Some(1),
			});
			assert_eq!(app.bookmark_sel, usize::MAX, "stale bookmark_sel must reset on new URL");
		}

		// 4. Now-playing indicator does not falsely collide on title prefixes
		{
			let mut app = fixture(egui::Context::default(), 0);
			app.tracks = vec![
				Track::new("11111111111", "Echo").unwrap(),
				Track::new("22222222222", "Echo (Live)").unwrap(),
			];
			app.playback_active = true;
			app.now = "Echo (Live)".into();
			app.now_is_placeholder = false;
			let out = render(&mut app, egui::vec2(660.0, 610.0), vec![]);
			let playing_arrows = out
				.shapes
				.iter()
				.filter(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text() == ">"))
				.count();
			assert_eq!(playing_arrows, 1, "only exact matching playing track must show '>'");
		}

		// 5. Cycling into AbLoop initializes full track A-B markers when unset
		{
			let mut app = fixture(egui::Context::default(), 2);
			app.playback_active = true;
			app.duration = 200.0;
			app.position = 40.0;
			app.repeat = RepeatMode::One;
			render(&mut app, egui::vec2(660.0, 610.0), vec![key(egui::Key::R)]);
			assert_eq!(app.repeat, RepeatMode::AbLoop);
			assert_eq!(app.ab_start, Some(0.0));
			assert_eq!(app.ab_end, Some(200.0));
		}

		// 6. Long bookmark title must NOT blow up window width: empty state, search controls, and 70% stay inside 460px!
		{
			let mut app = fixture(egui::Context::default(), 0);
			app.now = app.tr().now_placeholder.into();
			app.now_is_placeholder = true;
			app.status = StatusState::Ready;
			app.position = 0.0;
			app.duration = 0.0;
			let size = egui::vec2(460.0, 470.0);
			let out = dump_ppm(&mut app, size, "ui_empty_460x470.ppm");
			let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
			let empty_hint_visible = out.shapes.iter().any(|s| {
				if let egui::epaint::Shape::Text(t) = &s.shape
					&& t.galley.text().contains("URL")
					&& t.pos.y > 160.0
					&& t.pos.y < 340.0
				{
					vp.contains_rect(t.galley.rect.translate(t.pos.to_vec2()))
				} else {
					false
				}
			});
			assert!(empty_hint_visible, "empty state hint must stay centered inside 460px viewport");
			let lang_visible = out.shapes.iter().any(|s| {
				if let egui::epaint::Shape::Text(t) = &s.shape && t.galley.text() == "JA" {
					let b = t.galley.rect.translate(t.pos.to_vec2());
					vp.contains_rect(b) && b.min.x > 360.0
				} else {
					false
				}
			});
			assert!(lang_visible, "language ComboBox 'JA' must be cleanly visible on the right without overlap");
		}
		{
			let ctx = egui::Context::default();
			ctx.global_style_mut(|s| s.override_font_id = Some(egui::FontId::proportional(20.0)));
			let mut app = fixture(ctx, 5000);
			app.search_query = "Track 1".into();
			app.filter_dirty = true;
			app.next_cursor = Some(PageCursor::Buffered { remaining: vec![] });
			let size = egui::vec2(460.0, 470.0);
			let out = dump_ppm(&mut app, size, "ui_search_torture_460x470_20px.ppm");
			let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
			for label in ["Aa", "1111/5000"] {
				let ok = out.shapes.iter().any(|s| {
					if let egui::epaint::Shape::Text(t) = &s.shape && t.galley.text() == label {
						vp.contains_rect(t.galley.rect.translate(t.pos.to_vec2()))
					} else {
						false
					}
				});
				assert!(ok, "search control {label:?} clipped outside 460x470 @ 20px");
			}
		}
		{
			let mut app = fixture(egui::Context::default(), 5);
			app.playback_active = true;
			app.backend = Some(PlaybackBackend::Native(AudioEngine::start(
				app.event_tx.clone(),
				app.wake.clone(),
				0.7,
			)));
			app.position = 7425.0;
			app.duration = 10800.0;
			app.ab_start = Some(3665.0);
			app.ab_end = Some(7325.0);
			app.repeat = RepeatMode::AbLoop;
			let size = egui::vec2(460.0, 470.0);
			let out = dump_ppm(&mut app, size, "ui_lcd_ab_torture_460x470.ppm");
			let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
			let pct_on_transport_row = out.shapes.iter().any(|s| {
				if let egui::epaint::Shape::Text(t) = &s.shape && t.galley.text().contains("70%") {
					let b = t.galley.rect.translate(t.pos.to_vec2());
					vp.contains_rect(b) && b.min.y < 365.0
				} else {
					false
				}
			});
			assert!(pct_on_transport_row, "70% should stay on the same transport row at 460px");
			app.shutdown();
		}
	}

	#[test]
	fn sbtm_regressions_all_locales_fit_and_track_key_change_clears_ab_loop() {
		// Verify all 9 locales render without clipping at minimum 460x470 viewport
		for lang in Lang::ALL {
			let mut app = fixture(egui::Context::default(), 0);
			app.lang = lang;
			app.now = app.tr().now_placeholder.into();
			app.now_is_placeholder = true;
			app.status = StatusState::Ready;
			let size = egui::vec2(460.0, 470.0);
			render(&mut app, size, vec![]);
			let out = render(&mut app, size, vec![]);
			let vp = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
			for s in &out.shapes {
				if let egui::epaint::Shape::Text(t) = &s.shape {
					let b = t.galley.rect.translate(t.pos.to_vec2());
					assert!(
						b.max.x <= vp.max.x + 1.5 && b.max.y <= vp.max.y + 1.5,
						"locale {lang:?} text {:?} clipped outside {size:?}: {b:?}",
						t.galley.text()
					);
				}
			}
		}

		// BUG-E7: switching to a different track key with identical title must clear stale A-B loop
		let mut app = fixture(egui::Context::default(), 2);
		app.playback_active = true;
		app.duration = 200.0;
		app.now = "Untitled".into();
		app.playing_track_key = Some("yt:11111111111".into());
		app.ab_start = Some(10.0);
		app.ab_end = Some(50.0);
		app.repeat = RepeatMode::AbLoop;
		app.handle_event(EcoEvent::Mpv(json!({
			"event": "property-change",
			"name": "thumbnail-url",
			"data": {"key": "yt:22222222222", "url": "https://i.ytimg.com/vi/22222222222/mqdefault.jpg"}
		})));
		assert_eq!(app.ab_start, None, "track key change must clear stale A point");
		assert_eq!(app.ab_end, None, "track key change must clear stale B point");
		app.shutdown();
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
