//! 超省メモリ・CPUフレームバッファ表示抽象（Wayland 正確サイズ単一 `wl_shm` / X11 `softbuffer`）。
//!
//! `softbuffer` の Wayland 実装は 2のべき乗切り上げ＋ダブルバッファ＋物理HiDPI解像度により
//! 4Kタイル環境で 30 MiB 超の `/memfd` を消費する。
//! 本モジュールでは Wayland 上で:
//! 1. 論理 1x 解像度 (`set_buffer_scale(1)`)・正確バイト長・単一バッファで memfd を確保し、
//! 2. コンポジタがフレームを取り込んで `wl_buffer.release` を返した瞬間に
//!    `fallocate(FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE)` で memfd ページを OS へ返却する。
//!
//! これにより待機・再生中のフレームバッファ RSS をほぼ 0 MiB に保つ。

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::fs::File;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use winit::window::Window;

pub enum DisplaySurface {
	Wayland(Box<WaylandDisplay>),
	X11(X11Display),
}

impl DisplaySurface {
	pub fn new(window: Arc<Window>) -> Option<Self> {
		if let Some(wl) = WaylandDisplay::new(Arc::clone(&window)) {
			return Some(Self::Wayland(Box::new(wl)));
		}
		X11Display::new(window).map(Self::X11)
	}

	/// 描画対象のピクセル寸法 `(width, height)` と描画用 `pixels_per_point` を返す。
	/// Wayland では論理 1x で描画して HiDPI メモリ膨張を防ぐ。
	pub fn target_size_and_ppp(&self, window: &Window, ctx_zoom: f32) -> Option<(usize, usize, f32)> {
		let phys = window.inner_size();
		if phys.width == 0 || phys.height == 0 {
			return None;
		}
		match self {
			DisplaySurface::Wayland(_) => {
				let scale = window.scale_factor().max(1.0);
				let lw = ((phys.width as f64 / scale).round() as usize).max(1);
				let lh = ((phys.height as f64 / scale).round() as usize).max(1);
				Some((lw, lh, ctx_zoom))
			}
			DisplaySurface::X11(_) => {
				let ppp = window.scale_factor() as f32 * ctx_zoom;
				Some((phys.width as usize, phys.height as usize, ppp))
			}
		}
	}

	/// `draw` クロージャに `&mut [u32]` (`0x00RRGGBB`) を渡して描画し、画面へ転送する。
	pub fn present_with<F>(&mut self, width: usize, height: usize, draw: F)
	where
		F: FnOnce(&mut [u32]),
	{
		match self {
			DisplaySurface::Wayland(wl) => wl.present_with(width, height, draw),
			DisplaySurface::X11(x11) => x11.present_with(width, height, draw),
		}
	}

	/// コンポジタがバッファ解放済みか確認し、解放済みなら memfd ページを OS へ返却する。
	/// 戻り値: まだ未解放（後で再確認が必要）なら `false`、返却済みまたは不要なら `true`。
	pub fn try_reclaim(&mut self, roundtrip: bool) -> bool {
		match self {
			DisplaySurface::Wayland(wl) => wl.try_reclaim(roundtrip),
			DisplaySurface::X11(_) => true,
		}
	}

	/// ウィンドウ最小化・非表示時にフレームバッファを完全解放する。
	pub fn release_backing(&mut self) {
		match self {
			DisplaySurface::Wayland(wl) => wl.drop_buffer(),
			DisplaySurface::X11(x11) => x11.drop_surface(),
		}
	}
}

// ---------------------------------------------------------------------------
// Wayland 正確サイズ単一 wl_shm 実装
// ---------------------------------------------------------------------------

struct WlState;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WlState {
	fn event(
		_: &mut Self,
		_: &wl_registry::WlRegistry,
		_: wl_registry::Event,
		_: &GlobalListContents,
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
	}
}

impl Dispatch<wl_shm::WlShm, ()> for WlState {
	fn event(
		_: &mut Self,
		_: &wl_shm::WlShm,
		_: wl_shm::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
	}
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for WlState {
	fn event(
		_: &mut Self,
		_: &wl_shm_pool::WlShmPool,
		_: wl_shm_pool::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
	}
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for WlState {
	fn event(
		_: &mut Self,
		_: &wl_buffer::WlBuffer,
		event: wl_buffer::Event,
		released: &Arc<AtomicBool>,
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		if matches!(event, wl_buffer::Event::Release) {
			released.store(true, Ordering::SeqCst);
		}
	}
}

struct ExactShmBuffer {
	file: File,
	ptr: *mut u32,
	byte_len: usize,
	width: i32,
	height: i32,
	pool: wl_shm_pool::WlShmPool,
	buffer: wl_buffer::WlBuffer,
	released: Arc<AtomicBool>,
	punched: bool,
}

impl ExactShmBuffer {
	fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<WlState>, width: i32, height: i32) -> Option<Self> {
		let byte_len = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
		let fd = unsafe { libc::memfd_create(c"eco-shm".as_ptr(), libc::MFD_CLOEXEC) };
		if fd < 0 {
			return None;
		}
		let file = unsafe { File::from_raw_fd(fd) };
		if file.set_len(byte_len as u64).is_err() {
			return None;
		}
		let ptr = unsafe {
			libc::mmap(
				std::ptr::null_mut(),
				byte_len,
				libc::PROT_READ | libc::PROT_WRITE,
				libc::MAP_SHARED,
				file.as_raw_fd(),
				0,
			)
		};
		if ptr == libc::MAP_FAILED {
			return None;
		}
		let pool = shm.create_pool(file.as_fd(), byte_len as i32, qh, ());
		let released = Arc::new(AtomicBool::new(true));
		let buffer = pool.create_buffer(
			0,
			width,
			height,
			width * 4,
			wl_shm::Format::Xrgb8888,
			qh,
			Arc::clone(&released),
		);
		Some(Self {
			file,
			ptr: ptr.cast::<u32>(),
			byte_len,
			width,
			height,
			pool,
			buffer,
			released,
			punched: false,
		})
	}

	fn slice_mut(&mut self) -> &mut [u32] {
		self.punched = false;
		unsafe { std::slice::from_raw_parts_mut(self.ptr, self.byte_len / 4) }
	}

	/// `wl_buffer.release` 後に memfd の実ページを解放して RSS を 0 へ戻す。
	fn punch_hole(&mut self) {
		if self.punched || !self.released.load(Ordering::SeqCst) {
			return;
		}
		unsafe {
			libc::fallocate(
				self.file.as_raw_fd(),
				libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE,
				0,
				self.byte_len as libc::off_t,
			);
			libc::madvise(
				self.ptr.cast::<libc::c_void>(),
				self.byte_len,
				libc::MADV_DONTNEED,
			);
		}
		self.punched = true;
	}
}

impl Drop for ExactShmBuffer {
	fn drop(&mut self) {
		self.buffer.destroy();
		self.pool.destroy();
		unsafe {
			libc::munmap(self.ptr.cast::<libc::c_void>(), self.byte_len);
		}
	}
}

pub struct WaylandDisplay {
	conn: Option<Connection>,
	event_queue: EventQueue<WlState>,
	qh: QueueHandle<WlState>,
	shm: wl_shm::WlShm,
	surface: Option<wl_surface::WlSurface>,
	buffer: Option<ExactShmBuffer>,
	_window: Arc<Window>,
}

impl WaylandDisplay {
	fn new(window: Arc<Window>) -> Option<Self> {
		let RawDisplayHandle::Wayland(disp) = window.display_handle().ok()?.as_raw() else {
			return None;
		};
		let RawWindowHandle::Wayland(win) = window.window_handle().ok()?.as_raw() else {
			return None;
		};
		let backend = unsafe { Backend::from_foreign_display(disp.display.as_ptr().cast()) };
		let conn = Connection::from_backend(backend);
		let (globals, event_queue) = registry_queue_init::<WlState>(&conn).ok()?;
		let qh = event_queue.handle();
		let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).ok()?;
		let surface_id = unsafe {
			ObjectId::from_ptr(
				wl_surface::WlSurface::interface(),
				win.surface.as_ptr().cast(),
			)
		}
		.ok()?;
		let surface = wl_surface::WlSurface::from_id(&conn, surface_id).ok()?;
		surface.set_buffer_scale(1);
		Some(Self {
			conn: Some(conn),
			event_queue,
			qh,
			shm,
			surface: Some(surface),
			buffer: None,
			_window: window,
		})
	}

	fn present_with<F>(&mut self, width: usize, height: usize, draw: F)
	where
		F: FnOnce(&mut [u32]),
	{
		let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else {
			return;
		};
		if w <= 0 || h <= 0 {
			return;
		}
		let need_new = self
			.buffer
			.as_ref()
			.is_none_or(|b| b.width != w || b.height != h);
		if need_new {
			self.buffer = ExactShmBuffer::new(&self.shm, &self.qh, w, h);
		}
		let (Some(buf), Some(surface), Some(conn)) = (
			self.buffer.as_mut(),
			self.surface.as_ref(),
			self.conn.as_ref(),
		) else {
			return;
		};
		draw(buf.slice_mut());
		buf.released.store(false, Ordering::SeqCst);
		surface.set_buffer_scale(1);
		surface.attach(Some(&buf.buffer), 0, 0);
		surface.damage_buffer(0, 0, w, h);
		surface.commit();
		let _ = conn.flush();
		// コンポジタの取り込み完了（wl_buffer.release）が届いていれば即座に memfd を返却
		let _ = self.event_queue.dispatch_pending(&mut WlState);
		buf.punch_hole();
	}

	fn try_reclaim(&mut self, roundtrip: bool) -> bool {
		let Some(buf) = self.buffer.as_mut() else {
			return true;
		};
		if buf.punched {
			return true;
		}
		if !buf.released.load(Ordering::SeqCst) {
			if roundtrip {
				let _ = self.event_queue.roundtrip(&mut WlState);
			} else {
				let _ = self.event_queue.dispatch_pending(&mut WlState);
			}
		}
		buf.punch_hole();
		buf.punched
	}

	fn drop_buffer(&mut self) {
		self.buffer = None;
		if let Some(conn) = &self.conn {
			let _ = conn.flush();
		}
	}
}

impl Drop for WaylandDisplay {
	fn drop(&mut self) {
		self.buffer = None;
		self.surface = None;
		self.conn = None;
	}
}

// ---------------------------------------------------------------------------
// X11 フォールバック（softbuffer）
// ---------------------------------------------------------------------------

pub struct X11Display {
	window: Arc<Window>,
	context: softbuffer::Context<Arc<Window>>,
	surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
	size: (u32, u32),
}

impl X11Display {
	fn new(window: Arc<Window>) -> Option<Self> {
		let context = softbuffer::Context::new(Arc::clone(&window)).ok()?;
		let surface = softbuffer::Surface::new(&context, Arc::clone(&window)).ok()?;
		Some(Self {
			window,
			context,
			surface: Some(surface),
			size: (0, 0),
		})
	}

	fn present_with<F>(&mut self, width: usize, height: usize, draw: F)
	where
		F: FnOnce(&mut [u32]),
	{
		let (Some(w), Some(h)) = (NonZeroU32::new(width as u32), NonZeroU32::new(height as u32)) else {
			return;
		};
		if self.surface.is_none() {
			self.surface = softbuffer::Surface::new(&self.context, Arc::clone(&self.window)).ok();
			self.size = (0, 0);
		}
		let Some(surface) = self.surface.as_mut() else {
			return;
		};
		if self.size != (w.get(), h.get()) {
			if surface.resize(w, h).is_err() {
				return;
			}
			self.size = (w.get(), h.get());
		}
		if let Ok(mut buffer) = surface.buffer_mut() {
			draw(&mut buffer);
			let _ = buffer.present();
		}
	}

	fn drop_surface(&mut self) {
		self.surface = None;
		self.size = (0, 0);
	}
}
