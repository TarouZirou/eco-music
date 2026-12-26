//! Eco Music / Linux: egui + Pure-Rust CPU描画（winit + softbuffer）による超省メモリUI、
//! 音声専用mpvプロセスをオンデマンド制御し、再生中動画のサムネイルも同時表示する。

mod sw_render;

use eco_music::EcoEvent;
use eco_music::bookmarks::{self, Bookmark};
use eco_music::extract::{self, Track};
use eco_music::player::{self, PlayerHandle};
use eco_music::shuffle;
use eco_music::thumbnail;
use eco_music::urls;
use rand::SeedableRng;
use serde_json::{Value, json};
use std::io::{BufWriter, Write};
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use sw_render::SwRenderer;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId};

#[derive(Debug, Clone, Copy)]
enum UserEvent {
	Wake,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
	let proxy = event_loop.create_proxy();
	let mut runner = Runner::new(proxy);
	event_loop.run_app(&mut runner)?;
	Ok(())
}

struct Runner {
	proxy: EventLoopProxy<UserEvent>,
	window: Option<Arc<Window>>,
	sb_context: Option<softbuffer::Context<Arc<Window>>>,
	sb_surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
	surface_size: (u32, u32),
	egui_state: Option<egui_winit::State>,
	renderer: SwRenderer,
	app: Option<EcoMusic>,
	occluded: bool,
	needs_repaint: bool,
	repaint_at: Option<Instant>,
}

impl Runner {
	fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
		Self {
			proxy,
			window: None,
			sb_context: None,
			sb_surface: None,
			surface_size: (0, 0),
			egui_state: None,
			renderer: SwRenderer::new(),
			app: None,
			occluded: false,
			needs_repaint: true,
			repaint_at: None,
		}
	}

	fn paint_frame(&mut self, event_loop: &ActiveEventLoop) {
		if self.occluded {
			self.needs_repaint = false;
			return;
		}
		if self.sb_surface.is_none()
			&& let (Some(window), Some(ctx)) = (self.window.as_ref(), self.sb_context.as_ref())
		{
			self.sb_surface = softbuffer::Surface::new(ctx, Arc::clone(window)).ok();
			self.surface_size = (0, 0);
		}
		let (Some(window), Some(surface), Some(egui_state), Some(app)) = (
			self.window.as_ref(),
			self.sb_surface.as_mut(),
			self.egui_state.as_mut(),
			self.app.as_mut(),
		) else {
			return;
		};

		app.drain_events();
		self.needs_repaint = false;
		self.repaint_at = None;

		let size = window.inner_size();
		let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
			return;
		};

		let raw_input = egui_state.take_egui_input(window);
		let mut full_output = app.ctx.clone().run_ui(raw_input, |ui| {
			app.show_ui(ui);
		});

		egui_state.handle_platform_output_with_event_loop(
			window,
			event_loop,
			full_output.platform_output,
		);

		self.renderer.update_textures(&mut full_output.textures_delta);

		let ppp = full_output.pixels_per_point;
		let primitives = app.ctx.tessellate(full_output.shapes, ppp);
		let clear = app.ctx.global_style().visuals.panel_fill;

		let resized_ok = if self.surface_size != (w.get(), h.get()) {
			let ok = surface.resize(w, h).is_ok();
			if ok {
				self.surface_size = (w.get(), h.get());
			}
			ok
		} else {
			true
		};
		if resized_ok
			&& let Ok(mut buffer) = surface.buffer_mut()
		{
			self.renderer.paint(
				&mut buffer,
				w.get() as usize,
				h.get() as usize,
				ppp,
				clear,
				&primitives,
			);
			let _ = buffer.present();
		}

		self.renderer.free_textures(&mut full_output.textures_delta);

		if let Some(vp) = full_output.viewport_output.get(&egui::ViewportId::ROOT) {
			if vp.repaint_delay.is_zero() {
				self.needs_repaint = true;
			} else if vp.repaint_delay < Duration::from_secs(3600) {
				self.repaint_at = Some(Instant::now() + vp.repaint_delay);
			}
		}
	}

	fn update_control_flow(&self, event_loop: &ActiveEventLoop) {
		if self.needs_repaint && !self.occluded {
			if let Some(window) = &self.window {
				window.request_redraw();
			}
			event_loop.set_control_flow(ControlFlow::Wait);
		} else if let Some(deadline) = self.repaint_at {
			event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
		} else {
			event_loop.set_control_flow(ControlFlow::Wait);
		}
	}
}

impl ApplicationHandler<UserEvent> for Runner {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.window.is_some() {
			return;
		}
		let attrs = WindowAttributes::default()
			.with_title("Eco Music · 音声プレーヤー")
			.with_inner_size(LogicalSize::new(640.0_f64, 610.0_f64))
			.with_min_inner_size(LogicalSize::new(440.0_f64, 470.0_f64));
		let Ok(window) = event_loop.create_window(attrs) else {
			event_loop.exit();
			return;
		};
		let window = Arc::new(window);
		let Ok(sb_context) = softbuffer::Context::new(Arc::clone(&window)) else {
			event_loop.exit();
			return;
		};
		let Ok(sb_surface) = softbuffer::Surface::new(&sb_context, Arc::clone(&window)) else {
			event_loop.exit();
			return;
		};

		let egui_ctx = egui::Context::default();
		install_fonts(&egui_ctx);

		// フォントアトラスの初期幅を最小(1024px)に制限し、RAM消費を抑える
		let egui_state = egui_winit::State::new(
			egui_ctx.clone(),
			egui::ViewportId::ROOT,
			event_loop,
			Some(window.scale_factor() as f32),
			window.theme(),
			Some(1024),
		);

		let proxy = self.proxy.clone();
		let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
			let _ = proxy.send_event(UserEvent::Wake);
		});
		let ctx_wake = wake.clone();
		egui_ctx.set_request_repaint_callback(move |info| {
			if info.delay.is_zero() {
				ctx_wake();
			}
		});

		let app = EcoMusic::new(egui_ctx, wake);

		self.window = Some(window);
		self.sb_context = Some(sb_context);
		self.sb_surface = Some(sb_surface);
		self.egui_state = Some(egui_state);
		self.app = Some(app);
		self.needs_repaint = true;
		self.update_control_flow(event_loop);
	}

	fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: UserEvent) {
		if let Some(app) = self.app.as_mut() {
			app.drain_events();
		}
		self.needs_repaint = true;
		self.update_control_flow(event_loop);
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		if let Some(deadline) = self.repaint_at
			&& Instant::now() >= deadline
		{
			self.repaint_at = None;
			self.needs_repaint = true;
		}
		self.update_control_flow(event_loop);
	}

	fn window_event(
		&mut self,
		event_loop: &ActiveEventLoop,
		_window_id: WindowId,
		event: WindowEvent,
	) {
		match event {
			WindowEvent::CloseRequested => {
				if let Some(app) = self.app.as_mut()
					&& !app.exiting
				{
					app.exiting = true;
					app.shutdown();
				}
				event_loop.exit();
				return;
			}
			WindowEvent::Occluded(occluded) => {
				self.occluded = occluded;
				if occluded {
					// 最小化・非表示中はSHMフレームバッファを解放しバックグラウンド時のRAMを削減する
					self.sb_surface = None;
					self.surface_size = (0, 0);
					eco_music::trim_heap();
				} else {
					self.needs_repaint = true;
				}
			}
			WindowEvent::RedrawRequested => {
				self.paint_frame(event_loop);
			}
			other => {
				if let (Some(window), Some(egui_state)) =
					(self.window.as_ref(), self.egui_state.as_mut())
				{
					let resp = egui_state.on_window_event(window, &other);
					if resp.repaint || matches!(other, WindowEvent::Resized(_) | WindowEvent::Focused(_)) {
						self.needs_repaint = true;
					}
				}
			}
		}
		self.update_control_flow(event_loop);
	}

	fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
		if let Some(app) = self.app.as_mut()
			&& !app.exiting
		{
			app.exiting = true;
			app.shutdown();
		}
	}
}

/// フォントファイルを read-only `mmap`（`MAP_SHARED`）し、Private_Dirty ヒープ複製をゼロにする。
/// プロセス生存期間中ずっと有効な `&'static [u8]` を返す（実際に描画したグリフの4KBページのみ要求ページングされる）。
fn mmap_font_file(path: &Path) -> Option<&'static [u8]> {
	let file = std::fs::File::open(path).ok()?;
	let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
	if len == 0 || len > 128 * 1024 * 1024 {
		return None;
	}
	let ptr = unsafe {
		libc::mmap(
			std::ptr::null_mut(),
			len,
			libc::PROT_READ,
			libc::MAP_SHARED,
			file.as_raw_fd(),
			0,
		)
	};
	if ptr == libc::MAP_FAILED {
		return None;
	}
	// 先読み(readahead)を抑止し、実際に参照されたグリフの4KBページのみ要求ページングさせる
	unsafe {
		libc::madvise(ptr, len, libc::MADV_RANDOM);
	}
	// Safety: 読み取り専用マッピングであり、プロセス終了まで munmap しない。
	Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) })
}

/// システム標準フォント（英数優先＋CJKフォールバック）を `mmap` で登録する。
/// 英数フォントを先頭に置くことで行高をコンパクトに保ちつつ、内蔵デフォルトフォントを省いて
/// バイナリサイズとRAM消費の双方を削減する。
fn install_fonts(ctx: &egui::Context) {
	let mut fonts = egui::FontDefinitions::empty();
	let mut order: Vec<String> = Vec::new();
	if let Some(latin_path) = find_latin_font()
		&& let Some(bytes) = mmap_font_file(&latin_path)
	{
		fonts
			.font_data
			.insert("eco-latin".into(), egui::FontData::from_static(bytes).into());
		order.push("eco-latin".into());
	}
	if let Some(cjk_path) = find_cjk_font()
		&& let Some(bytes) = mmap_font_file(&cjk_path)
	{
		fonts
			.font_data
			.insert("eco-cjk".into(), egui::FontData::from_static(bytes).into());
		order.push("eco-cjk".into());
	}
	if order.is_empty() {
		return;
	}
	fonts
		.families
		.insert(egui::FontFamily::Proportional, order.clone());
	fonts.families.insert(egui::FontFamily::Monospace, order);
	ctx.set_fonts(fonts);
}

fn find_latin_font() -> Option<PathBuf> {
	const CANDIDATES: [&str; 6] = [
		"/usr/share/fonts/TTF/DejaVuSans.ttf",
		"/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
		"/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
		"/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
		"/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
		"/usr/share/fonts/noto/NotoSans-Regular.ttf",
	];
	for path in CANDIDATES {
		if PathBuf::from(path).is_file() {
			return Some(PathBuf::from(path));
		}
	}
	None
}

/// よくある場所から日本語対応フォントを探す。なければフォント領域を走査する。
fn find_cjk_font() -> Option<PathBuf> {
	const CANDIDATES: [&str; 5] = [
		"/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/noto-cjk/NotoSansCJKjp-Regular.otf",
		"/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/OTF/NotoSansCJK-Regular.ttc",
	];
	for path in CANDIDATES {
		if PathBuf::from(path).is_file() {
			return Some(PathBuf::from(path));
		}
	}
	let mut found = None;
	for root in ["/usr/share/fonts", "/usr/local/share/fonts"] {
		let root = PathBuf::from(root);
		if !root.is_dir() {
			continue;
		}
		let mut stack = vec![root];
		while let (Some(dir), true) = (stack.pop(), found.is_none()) {
			if let Ok(entries) = std::fs::read_dir(&dir) {
				for entry in entries.flatten() {
					let p = entry.path();
					if p.is_dir() {
						stack.push(p);
					} else if p
						.extension()
						.is_some_and(|e| e == "ttc" || e == "otf" || e == "ttf")
						&& p.to_string_lossy().contains("CJK")
					{
						found = Some(p);
						break;
					}
				}
			}
		}
		if found.is_some() {
			break;
		}
	}
	found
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

const PLAYING_STATUS: &str = "再生中 · 先読み最大90秒 / 圧縮データ4MiB";

struct EcoMusic {
	ctx: egui::Context,
	wake: Arc<dyn Fn() + Send + Sync>,
	event_tx: mpsc::Sender<EcoEvent>,
	events: Receiver<EcoEvent>,
	player: Option<PlayerHandle>,
	player_ready: bool,
	pending_play: Option<bool>,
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
	exiting: bool,
}

impl EcoMusic {
	fn new(ctx: egui::Context, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
		let (tx, events) = mpsc::channel();
		let tools_ok = player::has_required_tools();
		let path = playlists_path();
		Self {
			ctx,
			wake,
			event_tx: tx,
			events,
			// 遅延起動: 再生開始まで mpv を起動せず、待機時メモリを0MiBに抑える
			player: None,
			player_ready: false,
			pending_play: None,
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
			generation: 0,
			cancel: Arc::new(AtomicBool::new(false)),
			extraction_thread: None,
			selected: None,
			now: "再生リストURLを入力してください".into(),
			status: if tools_ok {
				"準備完了".into()
			} else {
				"mpv と yt-dlp が必要です。READMEのインストール手順を参照してください。".into()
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

	fn shutdown(&mut self) {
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
		self.pending_play = None;
		self.player_ready = false;
		if let Some(mut player) = self.player.take() {
			player.close();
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
		// 前スレッドが終了済みなら回収する（UIスレッドをブロックしない）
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

	fn cmd(&self, args: &[Value]) {
		if let Some(player) = &self.player {
			player.command(args);
		}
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
		// The completion event can arrive just before the previous worker exits.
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
		if self.player.is_none() {
			self.player_ready = false;
			self.pending_play = Some(selected);
			self.player = player::start(self.event_tx.clone(), self.wake.clone());
			if self.player.is_some() {
				self.status = "プレーヤーを起動中…".into();
			} else {
				self.pending_play = None;
			}
			return;
		}
		if !self.player_ready {
			self.pending_play = Some(selected);
			return;
		}
		self.start_queue(selected);
	}

	fn start_queue(&mut self, selected: bool) {
		let Some(player) = self.player.as_ref() else {
			return;
		};
		if self.tracks.is_empty() {
			return;
		}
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
		// 要素本体(タイトル文字列)をコピーせずインデックス配列のみでシャッフルする
		let order = shuffle::ordered_indices(self.tracks.len(), self.shuffle, selected_index, &mut rng);
		let queue_path = player.queue_path();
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
		if let Some(&first_idx) = order.first() {
			let first_id = self.tracks[first_idx].id;
			self.now = self.tracks[first_idx].title.as_ref().to_owned();
			self.request_thumbnail(first_id);
		}
		let queue_path = queue_path.to_string_lossy().into_owned();
		self.cmd(&[json!("loadlist"), Value::from(queue_path), json!("replace")]);
		self.cmd(&[json!("set_property"), json!("pause"), json!(false)]);
		self.set_repeat();
		self.status = "音声を取得中…".into();
	}

	fn set_repeat(&self) {
		self.cmd(&[
			json!("set_property"),
			json!("loop-playlist"),
			Value::from(if self.repeat { "inf" } else { "no" }),
		]);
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

	fn drain_events(&mut self) {
		for _ in 0..200 {
			match self.events.try_recv() {
				Ok(event) => self.handle_event(event),
				Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
			}
		}
	}

	fn handle_event(&mut self, event: EcoEvent) {
		match event {
			EcoEvent::Ready => {
				self.ready = true;
				self.player_ready = true;
				if let Some(selected) = self.pending_play.take() {
					self.start_queue(selected);
				} else {
					self.status = "準備完了".into();
				}
			}
			EcoEvent::PlayerError(msg) => {
				self.player_ready = false;
				self.pending_play = None;
				self.player = None;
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
			EcoEvent::Mpv(value) => self.handle_mpv(value),
		}
	}

	fn handle_mpv(&mut self, value: Value) {
		let obj = match value.as_object() {
			Some(o) => o,
			None => return,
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
						// 旧実装では補充中の文言が残り続けたので false 時に戻す
						if data == Some(&Value::Bool(true)) {
							self.status = "バッファ補充中…".into();
						} else {
							self.status = PLAYING_STATUS.into();
						}
					}
					"pause" => {
						if data == Some(&Value::Bool(true)) {
							self.status = "一時停止".into();
						} else {
							self.status = PLAYING_STATUS.into();
						}
					}
					_ => {}
				}
			}
			Some("file-loaded") => {
				self.status = PLAYING_STATUS.into();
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

	fn show_ui(&mut self, ui: &mut egui::Ui) {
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

		let mut play_clicked = false;
		let mut play_selected = false;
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
				let active = self.ready && self.player.is_some();
				ui.add_enabled_ui(active, |ui| {
					if ui.button("前へ").clicked() {
						self.cmd(&[json!("playlist-prev"), json!("weak")]);
					}
					if ui.button("再生 / 一時停止").clicked() {
						self.cmd(&[json!("cycle"), json!("pause")]);
					}
					if ui.button("次へ").clicked() {
						self.cmd(&[json!("playlist-next"), json!("weak")]);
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

		egui::CentralPanel::default().show(ui, |ui| {
			ui.heading("Eco Music");
			ui.label("音声再生＋サムネイル · 公開 / 限定公開の再生リスト");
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
}

impl Drop for EcoMusic {
	fn drop(&mut self) {
		self.shutdown();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fixture(ctx: egui::Context, track_count: usize) -> EcoMusic {
		install_fonts(&ctx);
		let (event_tx, events) = mpsc::channel();
		let title = "A very long playlist and track title ".repeat(100);
		EcoMusic {
			ctx,
			wake: Arc::new(|| {}),
			event_tx,
			events,
			player: None,
			player_ready: false,
			pending_play: None,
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
							// Bottom panels use the previous frame's measured height.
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
										"clipped {label}: {bounds:?}, clip {clip:?}, viewport {viewport:?}, {count}, {ready}, {font_size}, {with_thumb}"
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
		// 古いトークンは無視される
		app.handle_event(EcoEvent::Thumbnail {
			token: 2,
			id,
			image: img.clone(),
		});
		assert!(app.thumbnail.is_none());
		// 現行トークンは適用される
		app.handle_event(EcoEvent::Thumbnail {
			token: 3,
			id,
			image: img,
		});
		assert!(app.thumbnail.is_some());
		// 停止時にテクスチャが解放される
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
