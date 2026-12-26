//! Eco Music / Linux エントリポイント。
//!
//! `winit` イベントループと `ui::display`（正確サイズ単一 Wayland `wl_shm` / X11 `softbuffer`）、
//! `ui::sw_render`（Pure-Rust CPU ラスタライザ）、`ui::fonts`（`mmap`＋描画後 `MADV_DONTNEED`）
//! を疎結合に統合する。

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
use winit::window::{Window, WindowAttributes, WindowId};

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
	occluded: bool,
	needs_repaint: bool,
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
			occluded: false,
			needs_repaint: true,
			repaint_at: None,
			reclaim_at: None,
		}
	}

	fn paint_frame(&mut self, event_loop: &ActiveEventLoop) {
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

		let Some((buf_w, buf_h, paint_ppp)) =
			display.target_size_and_ppp(window, app.ctx.zoom_factor())
		else {
			return;
		};

		let mut raw_input = egui_state.take_egui_input(window);
		if matches!(display, DisplaySurface::Wayland(_)) {
			// Wayland論理1xバッファに合わせて1:1グリフ描画と省メモリ化を両立する
			raw_input
				.viewports
				.entry(egui::ViewportId::ROOT)
				.or_default()
				.native_pixels_per_point = Some(1.0);
		}
		let mut full_output = app.ctx.clone().run_ui(raw_input, |ui| {
			app.show_ui(ui);
		});

		egui_state.handle_platform_output_with_event_loop(
			window,
			event_loop,
			full_output.platform_output,
		);

		self.renderer.update_textures(&mut full_output.textures_delta);

		let primitives = app.ctx.tessellate(full_output.shapes, paint_ppp);
		let clear = app.ctx.global_style().visuals.panel_fill;

		display.present_with(buf_w, buf_h, |buffer| {
			self.renderer
				.paint(buffer, buf_w, buf_h, paint_ppp, clear, &primitives);
		});

		self.renderer.free_textures(&mut full_output.textures_delta);
		// アトラスへ転送済みのフォントページをプロセス RSS から即時返却する（約19MiB削減）
		self.fonts.release_pages();
		// 100ms後に1度だけ wl_buffer.release を確認し、SHM memfd を解放する
		self.reclaim_at = if display.try_reclaim(false) {
			None
		} else {
			Some(Instant::now() + Duration::from_millis(100))
		};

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
		} else {
			let next = match (self.repaint_at, self.reclaim_at) {
				(Some(a), Some(b)) => Some(a.min(b)),
				(a, b) => a.or(b),
			};
			if let Some(deadline) = next {
				event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
			} else {
				event_loop.set_control_flow(ControlFlow::Wait);
			}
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
		let Some(display) = DisplaySurface::new(Arc::clone(&window)) else {
			event_loop.exit();
			return;
		};

		let egui_ctx = egui::Context::default();
		self.fonts = FontStore::install(&egui_ctx);
		ui::theme::apply_legacy_style(&egui_ctx);

		// フォントアトラス初期幅を最小(1024px)へ制限し、Wayland時は論理1xのscaleを渡す
		let native_ppp = match &display {
			DisplaySurface::Wayland(_) => Some(1.0),
			DisplaySurface::X11(_) => Some(window.scale_factor() as f32),
		};
		let egui_state = egui_winit::State::new(
			egui_ctx.clone(),
			egui::ViewportId::ROOT,
			event_loop,
			native_ppp,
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

		let mut app = EcoMusic::new(egui_ctx, wake);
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
		if let Some(deadline) = self.reclaim_at
			&& now >= deadline
		{
			self.reclaim_at = None;
			if let Some(display) = self.display.as_mut() {
				display.try_reclaim(true);
			}
		} else if let Some(display) = self.display.as_mut()
			&& display.try_reclaim(false)
		{
			self.reclaim_at = None;
		}
		if let Some(deadline) = self.repaint_at
			&& now >= deadline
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
					if let Some(display) = self.display.as_mut() {
						display.release_backing();
					}
					self.fonts.release_pages();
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
