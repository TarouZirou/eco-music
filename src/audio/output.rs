//! 動的ロード（`dlopen`）による超省メモリ PCM 音声出力。
//!
//! 優先順:
//! 1. `libpulse-simple.so.0`（PipeWire-Pulse / PulseAudio — デスクトップ標準出力先へ自動ルーティング）
//! 2. `libasound.so.2`（ALSA `default` — PulseAudio 非稼働環境向けフォールバック）

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
/// 目標バッファ長（200ms = 48000 * 2ch * 2bytes * 0.2s = 38,400 bytes）。
const TARGET_BUFFER_BYTES: u32 = SAMPLE_RATE * CHANNELS * 2 / 5;

// --- PulseAudio Simple ---
#[repr(C)]
struct PaSampleSpec {
	format: c_int, // PA_SAMPLE_S16LE = 3
	rate: u32,
	channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
	maxlength: u32,
	tlength: u32,
	prebuf: u32,
	minreq: u32,
	fragsize: u32,
}

type FnPaSimpleNew = unsafe extern "C" fn(
	*const c_char,
	*const c_char,
	c_int,
	*const c_char,
	*const c_char,
	*const PaSampleSpec,
	*const c_void,
	*const PaBufferAttr,
	*mut c_int,
) -> *mut c_void;
type FnPaSimpleWrite = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type FnPaSimpleFlush = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type FnPaSimpleDrain = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type FnPaSimpleFree = unsafe extern "C" fn(*mut c_void);

struct PulseLib {
	new: FnPaSimpleNew,
	write: FnPaSimpleWrite,
	flush: FnPaSimpleFlush,
	drain: FnPaSimpleDrain,
	free: FnPaSimpleFree,
}

unsafe impl Send for PulseLib {}
unsafe impl Sync for PulseLib {}

fn load_pulse() -> Option<&'static PulseLib> {
	static LIB: OnceLock<Option<PulseLib>> = OnceLock::new();
	LIB.get_or_init(|| {
		let h = unsafe {
			libc::dlopen(
				c"libpulse-simple.so.0".as_ptr(),
				libc::RTLD_LAZY | libc::RTLD_LOCAL,
			)
		};
		if h.is_null() {
			return None;
		}
		macro_rules! sym {
			($name:literal, $ty:ty) => {{
				let p = unsafe { libc::dlsym(h, $name.as_ptr()) };
				if p.is_null() {
					unsafe { libc::dlclose(h) };
					return None;
				}
				unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
			}};
		}
		Some(PulseLib {
			new: sym!(c"pa_simple_new", FnPaSimpleNew),
			write: sym!(c"pa_simple_write", FnPaSimpleWrite),
			flush: sym!(c"pa_simple_flush", FnPaSimpleFlush),
			drain: sym!(c"pa_simple_drain", FnPaSimpleDrain),
			free: sym!(c"pa_simple_free", FnPaSimpleFree),
		})
	})
	.as_ref()
}

// --- ALSA ---
const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

type FnSndPcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type FnSndPcmSetParams =
	unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type FnSndPcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long;
type FnSndPcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type FnSndPcmDrop = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSndPcmDrain = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSndPcmPrepare = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSndPcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;

struct AlsaLib {
	open: FnSndPcmOpen,
	set_params: FnSndPcmSetParams,
	writei: FnSndPcmWritei,
	recover: FnSndPcmRecover,
	drop_pcm: FnSndPcmDrop,
	drain: FnSndPcmDrain,
	prepare: FnSndPcmPrepare,
	close: FnSndPcmClose,
}

unsafe impl Send for AlsaLib {}
unsafe impl Sync for AlsaLib {}

fn load_alsa() -> Option<&'static AlsaLib> {
	static LIB: OnceLock<Option<AlsaLib>> = OnceLock::new();
	LIB.get_or_init(|| {
		let h = unsafe { libc::dlopen(c"libasound.so.2".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
		if h.is_null() {
			return None;
		}
		macro_rules! sym {
			($name:literal, $ty:ty) => {{
				let p = unsafe { libc::dlsym(h, $name.as_ptr()) };
				if p.is_null() {
					unsafe { libc::dlclose(h) };
					return None;
				}
				unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
			}};
		}
		Some(AlsaLib {
			open: sym!(c"snd_pcm_open", FnSndPcmOpen),
			set_params: sym!(c"snd_pcm_set_params", FnSndPcmSetParams),
			writei: sym!(c"snd_pcm_writei", FnSndPcmWritei),
			recover: sym!(c"snd_pcm_recover", FnSndPcmRecover),
			drop_pcm: sym!(c"snd_pcm_drop", FnSndPcmDrop),
			drain: sym!(c"snd_pcm_drain", FnSndPcmDrain),
			prepare: sym!(c"snd_pcm_prepare", FnSndPcmPrepare),
			close: sym!(c"snd_pcm_close", FnSndPcmClose),
		})
	})
	.as_ref()
}

enum SinkInner {
	Pulse {
		lib: &'static PulseLib,
		stream: *mut c_void,
	},
	Alsa {
		lib: &'static AlsaLib,
		pcm: *mut c_void,
	},
}

pub struct AudioSink(SinkInner);

unsafe impl Send for AudioSink {}

impl AudioSink {
	/// PipeWire/PulseAudio を最優先で開き、利用不可なら ALSA へフォールバックする。
	pub fn open() -> Option<Self> {
		if let Some(sink) = Self::open_pulse() {
			return Some(sink);
		}
		Self::open_alsa()
	}

	fn open_pulse() -> Option<Self> {
		let lib = load_pulse()?;
		let spec = PaSampleSpec {
			format: 3, // PA_SAMPLE_S16LE
			rate: SAMPLE_RATE,
			channels: CHANNELS as u8,
		};
		let attr = PaBufferAttr {
			maxlength: u32::MAX,
			tlength: TARGET_BUFFER_BYTES,
			prebuf: u32::MAX,
			minreq: u32::MAX,
			fragsize: u32::MAX,
		};
		let mut err = 0;
		let stream = unsafe {
			(lib.new)(
				std::ptr::null(),
				c"eco-music".as_ptr(),
				1, // PA_STREAM_PLAYBACK
				std::ptr::null(),
				c"music".as_ptr(),
				&spec,
				std::ptr::null(),
				&attr,
				&mut err,
			)
		};
		if stream.is_null() {
			return None;
		}
		Some(Self(SinkInner::Pulse { lib, stream }))
	}

	fn open_alsa() -> Option<Self> {
		let lib = load_alsa()?;
		let mut pcm: *mut c_void = std::ptr::null_mut();
		let rc = unsafe { (lib.open)(&mut pcm, c"default".as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
		if rc < 0 || pcm.is_null() {
			return None;
		}
		let rc = unsafe {
			(lib.set_params)(
				pcm,
				SND_PCM_FORMAT_S16_LE,
				SND_PCM_ACCESS_RW_INTERLEAVED,
				CHANNELS,
				SAMPLE_RATE,
				1,       // allow software resampling
				150_000, // 150ms buffer
			)
		};
		if rc < 0 {
			unsafe {
				(lib.close)(pcm);
			}
			return None;
		}
		Some(Self(SinkInner::Alsa { lib, pcm }))
	}

	/// インターリーブ済み S16LE ステレオ PCM（`frames` サンプル/ch）を出力する。
	pub fn write_frames(&mut self, pcm_interleaved: &[i16], frames: usize) -> bool {
		if frames == 0 {
			return true;
		}
		match &mut self.0 {
			SinkInner::Pulse { lib, stream } => {
				let bytes = frames * CHANNELS as usize * std::mem::size_of::<i16>();
				let mut err = 0;
				let rc = unsafe {
					(lib.write)(
						*stream,
						pcm_interleaved.as_ptr() as *const c_void,
						bytes,
						&mut err,
					)
				};
				rc >= 0
			}
			SinkInner::Alsa { lib, pcm } => {
				let mut written = 0usize;
				while written < frames {
					let ptr = unsafe { pcm_interleaved.as_ptr().add(written * CHANNELS as usize) };
					let rc = unsafe { (lib.writei)(*pcm, ptr as *const c_void, (frames - written) as c_ulong) };
					if rc < 0 {
						let rec = unsafe { (lib.recover)(*pcm, rc as c_int, 1) };
						if rec < 0 {
							return false;
						}
					} else {
						written += rc as usize;
					}
				}
				true
			}
		}
	}

	/// 曲の正常終了時にバッファ内の残り音声を鳴らし切る。
	pub fn drain(&mut self) {
		match &mut self.0 {
			SinkInner::Pulse { lib, stream } => {
				let mut err = 0;
				unsafe {
					(lib.drain)(*stream, &mut err);
				}
			}
			SinkInner::Alsa { lib, pcm } => unsafe {
				(lib.drain)(*pcm);
			},
		}
	}

	/// 一時停止・停止時に再生バッファを即座に破棄して無音化する。
	pub fn drop_buffered(&mut self) {
		match &mut self.0 {
			SinkInner::Pulse { lib, stream } => {
				let mut err = 0;
				unsafe {
					(lib.flush)(*stream, &mut err);
				}
			}
			SinkInner::Alsa { lib, pcm } => unsafe {
				(lib.drop_pcm)(*pcm);
				(lib.prepare)(*pcm);
			},
		}
	}
}

impl Drop for AudioSink {
	fn drop(&mut self) {
		match &mut self.0 {
			SinkInner::Pulse { lib, stream } => {
				let mut err = 0;
				unsafe {
					(lib.flush)(*stream, &mut err);
					(lib.free)(*stream);
				}
			}
			SinkInner::Alsa { lib, pcm } => unsafe {
				(lib.drop_pcm)(*pcm);
				(lib.close)(*pcm);
			},
		}
	}
}
