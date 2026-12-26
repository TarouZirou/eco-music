//! 超省メモリ・CPUフレームバッファ表示抽象（Wayland 遅延ダブルバッファ `wl_shm` / X11 `softbuffer`）。
//!
//! `softbuffer` の Wayland 実装は 2のべき乗切り上げ＋常時ダブルバッファ＋物理HiDPI解像度により
//! 4K環境で 30 MiB 超の `/memfd` を消費する。
//! 本モジュールでは Wayland 上で:
//! 1. 論理 1x 解像度 (`set_buffer_scale(1)`)・正確バイト長で memfd を確保し、
//! 2. `wl_buffer.release` 未受信のバッファを決して上書きせず（必要時のみ 2 枚目を遅延確保）、
//!    マウス移動等の高頻度描画でもチラつき・ティアリングを完全に防止する。
//! 3. 描画が落ち着いた待機時（300ms 無操作後）に余剰 2 枚目バッファを破棄して 1 枚運用へ戻し、
//!    最小化・非表示時は全バッファを即時解放する。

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
	/// 戻り値: 画面へ提出できた場合は `true`、コンポジタが全バッファを占有中で再試行が必要な場合は `false`。
	pub fn present_with<F>(&mut self, width: usize, height: usize, draw: F) -> bool
	where
		F: FnOnce(&mut [u32]),
	{
		match self {
			DisplaySurface::Wayland(wl) => wl.present_with(width, height, draw),
			DisplaySurface::X11(x11) => {
				x11.present_with(width, height, draw);
				true
			}
		}
	}

	/// 待機時に余剰な2枚目バッファがコンポジタから解放済みであれば破棄する。
	/// 戻り値: これ以上の回収が不要なら `true`、まだ未解放で再確認が必要なら `false`。
	pub fn try_reclaim(&mut self, roundtrip: bool) -> bool {
		match self {
			DisplaySurface::Wayland(wl) => wl.try_reclaim(roundtrip),
			DisplaySurface::X11(_) => true,
		}
	}

	/// ウィンドウ最小化・非表示時にフレームバッファを完全解放する。
	pub fn release_backing(&mut self) {
		match self {
			DisplaySurface::Wayland(wl) => wl.drop_buffers(),
			DisplaySurface::X11(x11) => x11.drop_surface(),
		}
	}
}

// ---------------------------------------------------------------------------
// Wayland 正確サイズ遅延ダブルバッファ wl_shm 実装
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
	_file: File,
	ptr: *mut u32,
	byte_len: usize,
	width: i32,
	height: i32,
	pool: wl_shm_pool::WlShmPool,
	buffer: wl_buffer::WlBuffer,
	released: Arc<AtomicBool>,
}

impl ExactShmBuffer {
	fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<WlState>, width: i32, height: i32) -> Option<Self> {
		let byte_len = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
		let fd = unsafe {
			let f = libc::memfd_create(
				c"eco-shm".as_ptr(),
				libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
			);
			if f >= 0 {
				f
			} else {
				libc::memfd_create(c"eco-shm".as_ptr(), libc::MFD_CLOEXEC)
			}
		};
		if fd < 0 {
			return None;
		}
		let file = unsafe { File::from_raw_fd(fd) };
		if file.set_len(byte_len as u64).is_err() {
			return None;
		}
		unsafe {
			let _ = libc::fcntl(
				file.as_raw_fd(),
				libc::F_ADD_SEALS,
				libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL,
			);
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
			_file: file,
			ptr: ptr.cast::<u32>(),
			byte_len,
			width,
			height,
			pool,
			buffer,
			released,
		})
	}

	fn is_released(&self) -> bool {
		self.released.load(Ordering::SeqCst)
	}

	fn slice_mut(&mut self) -> &mut [u32] {
		unsafe { std::slice::from_raw_parts_mut(self.ptr, self.byte_len / 4) }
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
	buffers: [Option<ExactShmBuffer>; 2],
	last_committed: Option<usize>,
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
			buffers: [None, None],
			last_committed: None,
			_window: window,
		})
	}

	/// Wayland ソケットから未処理イベントをノンブロッキングで取り込み、`wl_buffer.release` を反映する。
	fn poll_events(&mut self) {
		let _ = self.event_queue.dispatch_pending(&mut WlState);
		if let Some(guard) = self.event_queue.prepare_read() {
			let mut pfd = libc::pollfd {
				fd: guard.connection_fd().as_raw_fd(),
				events: libc::POLLIN,
				revents: 0,
			};
			let ready = unsafe { libc::poll(&mut pfd, 1, 0) };
			if ready > 0 && (pfd.revents & libc::POLLIN) != 0 {
				let _ = guard.read();
				let _ = self.event_queue.dispatch_pending(&mut WlState);
			} else {
				drop(guard);
			}
		}
	}

	/// 解放済みバッファのスロットを選択する（2枚存在時は直前提出以外のスロットを優先してピンポン運用）。
	fn pick_released_slot(&self) -> Option<usize> {
		let order = match self.last_committed {
			Some(0) => [1, 0],
			_ => [0, 1],
		};
		order
			.into_iter()
			.find(|&i| self.buffers[i].as_ref().is_some_and(ExactShmBuffer::is_released))
	}

	fn present_with<F>(&mut self, width: usize, height: usize, draw: F) -> bool
	where
		F: FnOnce(&mut [u32]),
	{
		let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else {
			return true;
		};
		if w <= 0 || h <= 0 {
			return true;
		}
		self.poll_events();

		// リサイズ時は寸法不一致バッファを破棄する
		for (i, slot) in self.buffers.iter_mut().enumerate() {
			if slot.as_ref().is_some_and(|b| b.width != w || b.height != h) {
				*slot = None;
				if self.last_committed == Some(i) {
					self.last_committed = None;
				}
			}
		}

		// 1. 既存の解放済みバッファがあれば再利用（通常1Hz再生時はスロット0のみで完結）
		let slot_idx = if let Some(idx) = self.pick_released_slot() {
			idx
		} else if let Some(empty_idx) = self.buffers.iter().position(Option::is_none) {
			// 2. コンポジタが1枚目を保持中なら2枚目を遅延確保してチラつきを防ぐ
			let Some(buf) = ExactShmBuffer::new(&self.shm, &self.qh, w, h) else {
				return true;
			};
			self.buffers[empty_idx] = Some(buf);
			empty_idx
		} else {
			// 3. 両方未解放なら1度だけ roundtrip して最新の release を確認。それでも占有中なら上書きせず次フレームへ延期
			let _ = self.event_queue.roundtrip(&mut WlState);
			let Some(idx) = self.pick_released_slot() else {
				return false;
			};
			idx
		};

		let (Some(buf), Some(surface), Some(conn)) = (
			self.buffers[slot_idx].as_mut(),
			self.surface.as_ref(),
			self.conn.as_ref(),
		) else {
			return true;
		};

		draw(buf.slice_mut());
		buf.released.store(false, Ordering::SeqCst);
		surface.set_buffer_scale(1);
		surface.attach(Some(&buf.buffer), 0, 0);
		if surface.version() < 4 {
			surface.damage(0, 0, i32::MAX, i32::MAX);
		} else {
			surface.damage_buffer(0, 0, w, h);
		}
		surface.commit();
		let _ = conn.flush();
		self.last_committed = Some(slot_idx);
		true
	}

	fn try_reclaim(&mut self, roundtrip: bool) -> bool {
		let count = self.buffers.iter().filter(|b| b.is_some()).count();
		if count <= 1 {
			return true;
		}
		self.poll_events();
		if roundtrip {
			let _ = self.event_queue.roundtrip(&mut WlState);
		}
		// 待機中は直近表示中以外の解放済み2枚目バッファを破棄し、1枚運用へ戻す
		let mut dropped = false;
		for i in 0..2 {
			if Some(i) != self.last_committed
				&& self.buffers[i]
					.as_ref()
					.is_some_and(ExactShmBuffer::is_released)
			{
				self.buffers[i] = None;
				dropped = true;
			}
		}
		if dropped && let Some(conn) = &self.conn {
			let _ = conn.flush();
		}
		self.buffers.iter().filter(|b| b.is_some()).count() <= 1
	}

	fn drop_buffers(&mut self) {
		self.buffers = [None, None];
		self.last_committed = None;
		if let Some(conn) = &self.conn {
			let _ = conn.flush();
		}
	}
}

impl Drop for WaylandDisplay {
	fn drop(&mut self) {
		self.buffers = [None, None];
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
