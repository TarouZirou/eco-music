//! Eco Music / Desktop エントリポイント。
//!
//! `winit` イベントループと `ui::display`（Wayland `wp_viewporter` HiDPI 遅延ダブルバッファ `wl_shm`
//! / X11・macOS・Windows `softbuffer`）、`ui::sw_render`（Pure-Rust CPU ラスタライザ）、`ui::fonts`（`mmap`＋解放）
//! を疎結合に統合する。

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod ui;

use std::sync::Arc;
use std::time::{Duration, Instant};
use ui::EcoMusic;
use ui::display::DisplaySurface;
use ui::fonts::FontStore;
use ui::sw_render::SwRenderer;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Icon, Window, WindowAttributes, WindowId};

/// 16x16 ドット絵アイコン（RGBA 生データ 1024B）を最近傍補間 4x（64x64）でウィンドウアイコンへ変換する。
const ICON_16X16_RGBA: &[u8; 16 * 16 * 4] = include_bytes!("../assets/icons/icon_16x16.rgba");

fn build_window_icon() -> Option<Icon> {
	const SRC: usize = 16;
	const SCALE: usize = 4;
	const DST: usize = SRC * SCALE;
	let mut out = vec![0u8; DST * DST * 4];
	for y in 0..DST {
		let sy = y / SCALE;
		for x in 0..DST {
			let sx = x / SCALE;
			let si = (sy * SRC + sx) * 4;
			let di = (y * DST + x) * 4;
			out[di..di + 4].copy_from_slice(&ICON_16X16_RGBA[si..si + 4]);
		}
	}
	Icon::from_rgba(out, DST as u32, DST as u32).ok()
}

/// マウス移動・連続スクロールを最大 40fps へ間引き、CPU 負荷とチラつきを抑える。
const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(25);
/// 描画が止まってから余剰バッファとフォント mmap ページを OS へ返却するまでの待機時間。
const IDLE_RECLAIM_DELAY: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy)]
enum UserEvent {
	Wake,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let (initial_url, autoplay) = parse_cli_args();
	let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
	let proxy = event_loop.create_proxy();
	let mut runner = Runner::new(proxy, initial_url, autoplay);
	event_loop.run_app(&mut runner)?;
	Ok(())
}

fn parse_cli_args() -> (Option<String>, bool) {
	let mut url = None;
	let mut autoplay = false;
	for arg in std::env::args().skip(1) {
		if arg == "--play" {
			autoplay = true;
		} else if url.is_none() && !arg.starts_with('-') {
			url = Some(arg);
		}
	}
	(url, autoplay)
}

struct Runner {
	proxy: EventLoopProxy<UserEvent>,
	initial_url: Option<String>,
	autoplay: bool,
	window: Option<Arc<Window>>,
	display: Option<DisplaySurface>,
	fonts: FontStore,
	egui_state: Option<egui_winit::State>,
	renderer: SwRenderer,
	app: Option<EcoMusic>,
	last_title: String,
	occluded: bool,
	needs_repaint: bool,
	redraw_requested: bool,
	last_paint: Option<Instant>,
	last_frame_hash: Option<u64>,
	repaint_at: Option<Instant>,
	reclaim_at: Option<Instant>,
}

impl Runner {
	fn new(proxy: EventLoopProxy<UserEvent>, initial_url: Option<String>, autoplay: bool) -> Self {
		Self {
			proxy,
			initial_url,
			autoplay,
			window: None,
			display: None,
			fonts: FontStore::default(),
			egui_state: None,
			renderer: SwRenderer::new(),
			app: None,
			last_title: String::new(),
			occluded: false,
			needs_repaint: true,
			redraw_requested: false,
			last_paint: None,
			last_frame_hash: None,
			repaint_at: None,
			reclaim_at: None,
		}
	}

	fn paint_frame(&mut self, event_loop: &ActiveEventLoop) {
		self.redraw_requested = false;
		if self.occluded {
			self.needs_repaint = false;
			return;
		}
		let (Some(window), Some(display), Some(egui_state), Some(app)) = (
			self.window.as_ref(),
			self.display.as_mut(),
			self.egui_state.as_mut(),
			self.app.as_mut(),
		) else {
			return;
		};

		app.drain_events();
		self.needs_repaint = false;
		self.repaint_at = None;

		// 言語切替時にウィンドウタイトルも同期する
		let title = app.window_title();
		if self.last_title != title {
			window.set_title(title);
			self.last_title = title.to_owned();
		}

		let Some(target) = display.frame_target(window, app.ctx.zoom_factor()) else {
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

		let textures_changed = !full_output.textures_delta.set.is_empty();
		self.renderer.update_textures(&mut full_output.textures_delta);
		// 新規グリフをアトラスへ転送した直後のみフォント mmap ページを返却（瞬間スパイク防止＆毎フレーム再フォルト回避）
		if textures_changed {
			self.fonts.release_pages();
		}

		let primitives = app.ctx.tessellate(full_output.shapes, target.paint_ppp);
		let clear = app.ctx.global_style().visuals.panel_fill;
		let frame_hash = hash_frame(
			target.buf_w,
			target.buf_h,
			target.paint_ppp,
			clear,
			&primitives,
		);
		let now = Instant::now();

		let presented = if !textures_changed && self.last_frame_hash == Some(frame_hash) {
			// マウス移動等で画面内容が1ピクセルも変化していないフレームはラスタライズ・Wayland提出を丸ごと省略する
			true
		} else {
			let ok = display.present_with(target, |buffer| {
				self.renderer.paint(
					buffer,
					target.buf_w,
					target.buf_h,
					target.paint_ppp,
					clear,
					&primitives,
				);
			});
			if ok {
				self.last_frame_hash = Some(frame_hash);
				self.reclaim_at = Some(now + IDLE_RECLAIM_DELAY);
			}
			ok
		};

		self.renderer.free_textures(&mut full_output.textures_delta);
		self.last_paint = Some(now);

		if !presented {
			self.needs_repaint = true;
		} else if let Some(vp) = full_output.viewport_output.get(&egui::ViewportId::ROOT) {
			if vp.repaint_delay.is_zero() {
				self.needs_repaint = true;
			} else if vp.repaint_delay < Duration::from_secs(3600) {
				self.repaint_at = Some(now + vp.repaint_delay);
			}
		}
	}

	fn update_control_flow(&mut self, event_loop: &ActiveEventLoop) {
		let now = Instant::now();
		let mut next_deadline: Option<Instant> = None;

		if self.needs_repaint && !self.occluded {
			let earliest = self
				.last_paint
				.map(|last| last + MIN_FRAME_INTERVAL)
				.unwrap_or(now);
			if now >= earliest {
				if !self.redraw_requested
					&& let Some(window) = &self.window
				{
					window.request_redraw();
					self.redraw_requested = true;
				}
			} else {
				next_deadline = Some(earliest);
			}
		}

		for cand in [self.repaint_at, self.reclaim_at].into_iter().flatten() {
			next_deadline = Some(match next_deadline {
				Some(cur) => cur.min(cand),
				None => cand,
			});
		}

		if let Some(deadline) = next_deadline {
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
			.with_title("Eco Music")
			.with_window_icon(build_window_icon())
			.with_inner_size(LogicalSize::new(660.0_f64, 610.0_f64))
			.with_min_inner_size(LogicalSize::new(460.0_f64, 470.0_f64));
		let Ok(window) = event_loop.create_window(attrs) else {
			event_loop.exit();
			return;
		};
		let window = Arc::new(window);
		let Some(display) = DisplaySurface::new(Arc::clone(&window)) else {
			event_loop.exit();
			return;
		};

		let egui_ctx = egui::Context::default();
		self.fonts = FontStore::install(&egui_ctx);
		ui::theme::apply_legacy_style(&egui_ctx);

		// ネイティブ HiDPI スケールで鮮明描画（最大テクスチャ幅 2048px で多言語・2x グリフに対応）
		let native_ppp = Some(window.scale_factor() as f32);
		let egui_state = egui_winit::State::new(
			egui_ctx.clone(),
			egui::ViewportId::ROOT,
			event_loop,
			native_ppp,
			window.theme(),
			Some(2048),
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

		let mut app = EcoMusic::new(egui_ctx, wake);
		let initial_title = app.window_title().to_owned();
		window.set_title(&initial_title);
		self.last_title = initial_title;

		if let Some(url) = self.initial_url.take() {
			app.open_initial_url(url, self.autoplay);
		}

		self.window = Some(window);
		self.display = Some(display);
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
		let now = Instant::now();
		if let Some(deadline) = self.repaint_at
			&& now >= deadline
		{
			self.repaint_at = None;
			self.needs_repaint = true;
		}
		if !self.needs_repaint
			&& let Some(deadline) = self.reclaim_at
			&& now >= deadline
		{
			self.reclaim_at = None;
			if let Some(display) = self.display.as_mut() {
				let _ = display.try_reclaim(true);
			}
			self.fonts.release_pages();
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
					self.last_frame_hash = None;
					if let Some(display) = self.display.as_mut() {
						display.release_backing();
					}
					self.fonts.release_pages();
					eco_music::trim_heap();
				} else {
					self.last_frame_hash = None;
					self.needs_repaint = true;
				}
			}
			WindowEvent::DroppedFile(path) => {
				if let Some(app) = self.app.as_mut() {
					app.open_dropped_path(path);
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
					if matches!(
						other,
						WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
					) {
						self.last_frame_hash = None;
					}
					if resp.repaint
						|| matches!(
							other,
							WindowEvent::Resized(_)
								| WindowEvent::ScaleFactorChanged { .. }
								| WindowEvent::Focused(_)
						)
					{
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

/// 描画プリミティブ列の軽量 FNV-1a ハッシュを計算し、無変化フレームの冗長ラスタライズを省略する。
fn hash_frame(
	width: usize,
	height: usize,
	ppp: f32,
	clear: egui::Color32,
	primitives: &[egui::ClippedPrimitive],
) -> u64 {
	let mut h: u64 = 0xcbf2_9ce4_8422_2325;
	let mut mix = |v: u64| {
		h ^= v;
		h = h.wrapping_mul(0x0000_0100_0000_01b3);
	};
	mix(width as u64);
	mix(height as u64);
	mix(ppp.to_bits() as u64);
	mix(u32::from_le_bytes(clear.to_array()) as u64);
	mix(primitives.len() as u64);
	for cp in primitives {
		mix(cp.clip_rect.min.x.to_bits() as u64);
		mix(cp.clip_rect.min.y.to_bits() as u64);
		mix(cp.clip_rect.max.x.to_bits() as u64);
		mix(cp.clip_rect.max.y.to_bits() as u64);
		if let egui::epaint::Primitive::Mesh(mesh) = &cp.primitive {
			match mesh.texture_id {
				egui::TextureId::Managed(id) => {
					mix(1);
					mix(id);
				}
				egui::TextureId::User(id) => {
					mix(2);
					mix(id);
				}
			}
			mix(mesh.indices.len() as u64);
			for &idx in &mesh.indices {
				mix(idx as u64);
			}
			mix(mesh.vertices.len() as u64);
			for v in &mesh.vertices {
				mix(v.pos.x.to_bits() as u64);
				mix(v.pos.y.to_bits() as u64);
				mix(v.uv.x.to_bits() as u64);
				mix(v.uv.y.to_bits() as u64);
				mix(u32::from_le_bytes(v.color.to_array()) as u64);
			}
		}
	}
	h
}
