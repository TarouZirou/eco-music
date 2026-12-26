//! Eco Music UI 層: アプリ状態・再生制御・サムネイル管理・egui レイアウト。

pub mod display;
pub mod fonts;
pub mod sw_render;

use eco_music::EcoEvent;
use eco_music::audio::{self, AudioEngine};
use eco_music::bookmarks::{self, Bookmark};
use eco_music::extract::{self, Track};
use eco_music::player::{self, PlayerHandle};
use eco_music::shuffle;
use eco_music::thumbnail;
use eco_music::urls;
use rand::SeedableRng;
use serde_json::{Value, json};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const PLAYING_STATUS_NATIVE: &str = "再生中 · ネイティブOpus / 先読み1.5MiB";
const PLAYING_STATUS_MPV: &str = "再生中 · mpvフォールバック / 先読み4MiB";

enum PlaybackBackend {
	Native(AudioEngine),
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
	use_native_audio: bool,
	backend: Option<PlaybackBackend>,
	bookmarks: Vec<Bookmark>,
	bookmark_sel: usize,
	url: String,
	tracks: Vec<Track>,
	loaded_url: String,
	loaded_title: String,
	shuffle: bool,
	repeat: bool,
	busy: bool,
	ready: bool,
	autoplay_after_load: bool,
	generation: u64,
	cancel: Arc<AtomicBool>,
	extraction_thread: Option<std::thread::JoinHandle<()>>,
	selected: Option<usize>,
	now: String,
	status: String,
	position: f64,
	duration: f64,
	thumbnail: Option<egui::TextureHandle>,
	thumbnail_id: Option<[u8; 11]>,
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
		let tools_ok = use_native_audio || player::has_required_tools();
		let path = playlists_path();
		Self {
			ctx,
			wake,
			event_tx: tx,
			events,
			use_native_audio,
			backend: None,
			bookmarks: bookmarks::read(&path),
			bookmark_sel: usize::MAX,
			url: String::new(),
			tracks: Vec::new(),
			loaded_url: String::new(),
			loaded_title: String::new(),
			shuffle: true,
			repeat: false,
			busy: false,
			ready: tools_ok,
			autoplay_after_load: false,
			generation: 0,
			cancel: Arc::new(AtomicBool::new(false)),
			extraction_thread: None,
			selected: None,
			now: "再生リストURLを入力してください".into(),
			status: if tools_ok {
				"準備完了".into()
			} else {
				"yt-dlp と curl / libopus（または mpv）が必要です。READMEを参照してください。".into()
			},
			position: 0.0,
			duration: 0.0,
			thumbnail: None,
			thumbnail_id: None,
			thumb_generation: 0,
			thumb_cancel: Arc::new(AtomicBool::new(false)),
			thumb_thread: None,
			error_popup: None,
			exiting: false,
		}
	}

	/// 起動引数で渡された再生リストURLを設定し、読み込みを開始する。
	pub fn open_initial_url(&mut self, url: String, autoplay: bool) {
		self.url = url;
		self.autoplay_after_load = autoplay;
		self.load();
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
				PlaybackBackend::Mpv { mut handle, .. } => handle.close(),
			}
		}
		self.clear_thumbnail();
		self.position = 0.0;
		self.duration = 0.0;
		eco_music::trim_heap();
	}

	fn clear_thumbnail(&mut self) {
		self.thumb_cancel.store(true, Ordering::Relaxed);
		self.thumb_generation += 1;
		self.thumbnail = None;
		self.thumbnail_id = None;
	}

	fn request_thumbnail(&mut self, id: [u8; 11]) {
		if self.thumbnail_id == Some(id) {
			return;
		}
		self.thumb_cancel.store(true, Ordering::Relaxed);
		self.thumb_generation += 1;
		let token = self.thumb_generation;
		self.thumbnail_id = Some(id);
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
		let id_str = std::str::from_utf8(&id).unwrap_or("").to_owned();
		self.thumb_thread = Some(std::thread::spawn(move || {
			if let Ok(image) = thumbnail::fetch_thumbnail(&id_str, &cancel)
				&& !cancel.load(Ordering::Relaxed)
				&& tx.send(EcoEvent::Thumbnail { token, id, image }).is_ok()
			{
				wake();
			}
		}));
	}

	fn load(&mut self) {
		if self.busy {
			return;
		}
		let url = match urls::playlist_url(&self.url) {
			Ok(u) => u,
			Err(e) => {
				self.error_popup = Some(e.0);
				return;
			}
		};
		self.busy = true;
		self.generation += 1;
		let token = self.generation;
		self.status = "再生リストを取得中…（全件取得）".into();
		if let Some(thread) = self.extraction_thread.take() {
			let _ = thread.join();
		}
		self.cancel.store(false, Ordering::SeqCst);
		let (tx, cancel, wake) = (self.event_tx.clone(), self.cancel.clone(), self.wake.clone());
		self.extraction_thread = Some(std::thread::spawn(move || {
			let result = extract::load_playlist(&url, &cancel);
			let event = match result {
				Ok((title, tracks)) => EcoEvent::Loaded {
					token,
					url,
					title,
					tracks,
				},
				Err(e) => EcoEvent::LoadError(e.to_string()),
			};
			if tx.send(event).is_ok() {
				wake();
			}
		}));
	}

	fn play(&mut self, selected: bool) {
		if !self.ready || self.tracks.is_empty() {
			return;
		}
		if self.use_native_audio {
			self.play_native(selected);
		} else {
			self.play_mpv(selected);
		}
	}

	fn build_order(&self, selected: bool) -> Vec<usize> {
		let mut rng = rand::rngs::StdRng::seed_from_u64(
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|d| d.as_nanos() as u64)
				.unwrap_or(0),
		);
		let selected_index = match (selected, self.selected) {
			(true, Some(i)) if i < self.tracks.len() => Some(i),
			_ => None,
		};
		shuffle::ordered_indices(self.tracks.len(), self.shuffle, selected_index, &mut rng)
	}

	fn play_native(&mut self, selected: bool) {
		let order = self.build_order(selected);
		if order.is_empty() {
			return;
		}
		let first = &self.tracks[order[0]];
		self.now = first.title.as_ref().to_owned();
		let first_id = first.id;
		let queue: Vec<Track> = order.into_iter().map(|i| self.tracks[i].clone()).collect();
		self.request_thumbnail(first_id);
		if !matches!(self.backend, Some(PlaybackBackend::Native(_))) {
			let engine = AudioEngine::start(self.event_tx.clone(), self.wake.clone());
			self.backend = Some(PlaybackBackend::Native(engine));
		}
		if let Some(PlaybackBackend::Native(engine)) = &self.backend {
			engine.load_queue(queue, self.repeat);
		}
		self.status = "音声を取得中…".into();
	}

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
			self.status = "プレーヤーを起動中…".into();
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

	fn start_mpv_queue(&mut self, selected: bool) {
		let order = self.build_order(selected);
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
			self.error_popup = Some(format!("再生キューを書き込めません: {e}"));
			return;
		}
		let first = &self.tracks[order[0]];
		self.now = first.title.as_ref().to_owned();
		let first_id = first.id;
		self.request_thumbnail(first_id);
		let queue_str = queue_path.to_string_lossy().into_owned();
		if let Some(PlaybackBackend::Mpv { handle, .. }) = &self.backend {
			handle.command(&[json!("loadlist"), Value::from(queue_str), json!("replace")]);
			handle.command(&[json!("set_property"), json!("pause"), json!(false)]);
			handle.command(&[
				json!("set_property"),
				json!("loop-playlist"),
				Value::from(if self.repeat { "inf" } else { "no" }),
			]);
		}
		self.status = "音声を取得中…".into();
	}

	fn set_repeat(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.set_repeat(self.repeat),
			Some(PlaybackBackend::Mpv { handle, .. }) => handle.command(&[
				json!("set_property"),
				json!("loop-playlist"),
				Value::from(if self.repeat { "inf" } else { "no" }),
			]),
			None => {}
		}
	}

	fn transport_prev(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.prev(),
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("playlist-prev"), json!("weak")]);
			}
			None => {}
		}
	}

	fn transport_toggle_pause(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.toggle_pause(),
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("cycle"), json!("pause")]);
			}
			None => {}
		}
	}

	fn transport_next(&self) {
		match &self.backend {
			Some(PlaybackBackend::Native(engine)) => engine.next(),
			Some(PlaybackBackend::Mpv { handle, .. }) => {
				handle.command(&[json!("playlist-next"), json!("weak")]);
			}
			None => {}
		}
	}

	fn playing_status(&self) -> &'static str {
		if self.use_native_audio {
			PLAYING_STATUS_NATIVE
		} else {
			PLAYING_STATUS_MPV
		}
	}

	fn save(&mut self) {
		let url = match urls::playlist_url(&self.url) {
			Ok(u) => u,
			Err(e) => {
				self.error_popup = Some(e.0);
				return;
			}
		};
		if url != self.loaded_url {
			self.error_popup = Some("先にこのリストを取得してください".into());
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
			self.error_popup = Some(format!("保存エラー: {e}"));
		}
	}

	fn remove(&mut self) {
		if self.bookmark_sel >= self.bookmarks.len() {
			return;
		}
		self.bookmarks.remove(self.bookmark_sel);
		self.bookmark_sel = usize::MAX;
		if let Err(e) = bookmarks::save(&playlists_path(), &self.bookmarks) {
			self.error_popup = Some(format!("保存エラー: {e}"));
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
					self.status = "準備完了".into();
				}
			}
			EcoEvent::PlayerError(msg) => {
				self.backend = None;
				self.status = msg;
			}
			EcoEvent::LoadError(msg) => {
				self.busy = false;
				self.status = msg;
			}
			EcoEvent::Loaded {
				token,
				url,
				title,
				tracks,
			} => {
				self.busy = false;
				if token != self.generation {
					return;
				}
				self.loaded_url = url;
				self.loaded_title = title.clone();
				self.tracks = tracks;
				self.selected = None;
				self.status = format!("{title} · {}曲", self.tracks.len());
				eco_music::trim_heap();
				if self.autoplay_after_load {
					self.autoplay_after_load = false;
					self.play(false);
				}
			}
			EcoEvent::Thumbnail { token, id, image } => {
				if token != self.thumb_generation || self.thumbnail_id != Some(id) {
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
						}
					}
					"path" => {
						if let Some(path) = data.and_then(Value::as_str)
							&& let Some(id) = urls::video_id_from_url(path)
						{
							self.request_thumbnail(id);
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
							self.status = "バッファ補充中…".into();
						} else {
							self.status = self.playing_status().into();
						}
					}
					"pause" => {
						if data == Some(&Value::Bool(true)) {
							self.status = "一時停止".into();
						} else {
							self.status = self.playing_status().into();
						}
					}
					_ => {}
				}
			}
			Some("file-loaded") => {
				self.status = self.playing_status().into();
			}
			Some("end-file") if obj.get("reason") == Some(&json!("error")) => {
				self.status =
					"この曲を再生できません。次の曲へ進みます。yt-dlpの更新も確認してください。".into();
			}
			Some("idle") => {
				self.status = "停止中".into();
			}
			_ => {}
		}
	}

	pub fn show_ui(&mut self, ui: &mut egui::Ui) {
		self.show_error_modal(ui);
		let (play_clicked, stop_clicked) = self.show_playback_panel(ui);
		let play_selected = self.show_playlist_panel(ui);

		if stop_clicked {
			self.stop_player();
			self.status = "停止中".into();
		}
		if play_clicked {
			self.play(false);
		}
		if play_selected {
			self.play(true);
		}
	}

	fn show_error_modal(&mut self, ui: &mut egui::Ui) {
		if let Some(message) = self.error_popup.clone() {
			egui::Window::new("エラー")
				.collapsible(false)
				.resizable(false)
				.anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
				.show(ui.ctx(), |ui| {
					ui.set_min_width(280.0);
					ui.label(&message);
					ui.vertical_centered(|ui| {
						if ui.button("OK").clicked() {
							self.error_popup = None;
						}
					});
				});
		}
	}

	fn show_playback_panel(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
		let mut play_clicked = false;
		let mut stop_clicked = false;
		egui::Panel::bottom("playback").show(ui, |ui| {
			ui.horizontal_wrapped(|ui| {
				if ui
					.add_enabled(
						self.ready && !self.tracks.is_empty(),
						egui::Button::new("再生"),
					)
					.clicked()
				{
					play_clicked = true;
				}
				let active = self.ready && self.backend.is_some();
				ui.add_enabled_ui(active, |ui| {
					if ui.button("前へ").clicked() {
						self.transport_prev();
					}
					if ui.button("再生 / 一時停止").clicked() {
						self.transport_toggle_pause();
					}
					if ui.button("次へ").clicked() {
						self.transport_next();
					}
					if ui.button("停止").clicked() {
						stop_clicked = true;
					}
				});
			});
			ui.add_space(4.0);
			ui.horizontal(|ui| {
				if let Some(tex) = &self.thumbnail {
					ui.add(
						egui::Image::new(tex)
							.fit_to_exact_size(egui::vec2(96.0, 54.0))
							.corner_radius(4.0),
					);
				}
				ui.vertical(|ui| {
					ui.add(egui::Label::new(&self.now).truncate());
					ui.label(format!(
						"{} / {}",
						fmt_clock(self.position),
						fmt_clock(self.duration)
					));
					ui.add(egui::Label::new(&self.status).truncate());
				});
			});
		});
		(play_clicked, stop_clicked)
	}

	fn show_playlist_panel(&mut self, ui: &mut egui::Ui) -> bool {
		let mut play_selected = false;
		egui::CentralPanel::default().show(ui, |ui| {
			ui.heading("Eco Music");
			ui.label("省メモリ音声再生＋サムネイル · 公開 / 限定公開の再生リスト");
			ui.add_space(10.0);

			let selected_text = self
				.bookmarks
				.get(self.bookmark_sel)
				.map(|b| b.title.clone())
				.unwrap_or_else(|| "登録済みリストを選択".into());
			let mut pick = self.bookmark_sel;
			ui.add_enabled_ui(!self.busy, |ui| {
				egui::ComboBox::from_id_salt("bookmarks")
					.selected_text(selected_text)
					.width(320.0)
					.show_ui(ui, |ui| {
						for (i, b) in self.bookmarks.iter().enumerate() {
							ui.selectable_value(&mut pick, i, &b.title);
						}
					});
			});
			if pick != self.bookmark_sel && pick < self.bookmarks.len() {
				self.bookmark_sel = pick;
				self.url = self.bookmarks[pick].url.clone();
				self.load();
			}

			ui.add(
				egui::TextEdit::singleline(&mut self.url)
					.hint_text("YouTube Musicの再生リストURL")
					.desired_width(f32::INFINITY),
			);
			ui.add_space(4.0);
			ui.horizontal(|ui| {
				if ui
					.add_enabled(!self.busy, egui::Button::new("リストを取得"))
					.clicked()
				{
					self.load();
				}
				if ui.button("登録").clicked() {
					self.save();
				}
				if ui.button("登録を削除").clicked() {
					self.remove();
				}
			});
			ui.add_space(4.0);
			ui.checkbox(
				&mut self.shuffle,
				"シャッフル（重複なし・次の再生開始時に適用）",
			);
			if ui.checkbox(&mut self.repeat, "全曲リピート").changed() {
				self.set_repeat();
			}
			ui.add_space(6.0);

			let row_height = ui.text_style_height(&egui::TextStyle::Body);
			let selected = self.selected;
			egui::ScrollArea::vertical()
				.auto_shrink([false, false])
				.show_rows(ui, row_height, self.tracks.len(), |ui, range| {
					for i in range {
						let is_selected = selected == Some(i);
						let response = ui.add(
							egui::Button::selectable(is_selected, &*self.tracks[i].title).truncate(),
						);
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

impl Drop for EcoMusic {
	fn drop(&mut self) {
		self.shutdown();
	}
}

fn playlists_path() -> PathBuf {
	let config = std::env::var_os("XDG_CONFIG_HOME")
		.map(PathBuf::from)
		.filter(|p| p.is_absolute())
		.unwrap_or_else(|| {
			PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
		});
	config.join("eco-music/playlists.json")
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
		let (event_tx, events) = mpsc::channel();
		let title = "A very long playlist and track title ".repeat(100);
		EcoMusic {
			ctx,
			wake: Arc::new(|| {}),
			event_tx,
			events,
			use_native_audio: true,
			backend: None,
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
			repeat: false,
			busy: false,
			ready: true,
			autoplay_after_load: false,
			generation: 0,
			cancel: Arc::new(AtomicBool::new(false)),
			extraction_thread: None,
			selected: None,
			now: title.clone(),
			status: title,
			position: 12.0,
			duration: 345.0,
			thumbnail: None,
			thumbnail_id: None,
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
		for size in [egui::vec2(440.0, 470.0), egui::vec2(640.0, 610.0)] {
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
							for _ in 0..3 {
								let output = render(&mut app, size, vec![]);
								let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
								let mut rows = Vec::new();
								for label in ["再生", "前へ", "再生 / 一時停止", "次へ", "停止"] {
									let matches: Vec<_> = output
										.shapes
										.iter()
										.filter_map(|shape| {
											if let egui::epaint::Shape::Text(text) = &shape.shape {
												(text.galley.text() == label)
													.then_some((shape.clip_rect, text))
											} else {
												None
											}
										})
										.collect();
									assert_eq!(
										matches.len(),
										1,
										"missing/duplicate {label}: {size:?}, {count}, {ready}, {font_size}, {with_thumb}"
									);
									let (clip, text) = matches[0];
									let bounds = text.galley.rect.translate(text.pos.to_vec2());
									assert!(
										viewport.contains_rect(bounds) && clip.contains_rect(bounds),
										"clipped {label}: {bounds:?}, clip {clip:?}, viewport {viewport:?}"
									);
									rows.push(bounds.top());
								}
								if size.x == 440.0 && font_size == 24.0 {
									assert!(
										rows.iter().any(|y| *y > rows[0] + font_size),
										"buttons did not wrap: {rows:?}"
									);
								}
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
	}

	#[test]
	fn clicking_a_virtual_row_selects_it_and_loading_clears_selection() {
		let mut app = fixture(egui::Context::default(), 5000);
		let size = egui::vec2(440.0, 470.0);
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
		});
		assert_eq!(app.selected, None);
	}

	#[test]
	fn thumbnail_event_replaces_and_stop_clears_texture() {
		let mut app = fixture(egui::Context::default(), 1);
		let id = *b"abcdefghijk";
		app.thumbnail_id = Some(id);
		app.thumb_generation = 3;
		let img = thumbnail::DecodedImage {
			width: 4,
			height: 2,
			rgba: vec![255; 4 * 2 * 4],
		};
		app.handle_event(EcoEvent::Thumbnail {
			token: 2,
			id,
			image: img.clone(),
		});
		assert!(app.thumbnail.is_none());
		app.handle_event(EcoEvent::Thumbnail {
			token: 3,
			id,
			image: img,
		});
		assert!(app.thumbnail.is_some());
		app.stop_player();
		assert!(app.thumbnail.is_none());
		assert!(app.thumbnail_id.is_none());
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
