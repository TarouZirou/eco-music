//! `libopus` の動的ロードによる省メモリ Opus デコーダ。
//!
//! ビルド時のCライブラリ依存を増やさず、実行時メモリ増加も約 236 KiB RSS に抑える。

use libloading::Library;
use std::ffi::c_void;
use std::sync::OnceLock;

pub const OPUS_SAMPLE_RATE: i32 = 48_000;
pub const OPUS_CHANNELS: i32 = 2;
/// 48kHz Opus 1フレームの最大サンプル数（120ms）。
pub const MAX_FRAME_SAMPLES: usize = 5760;

type FnOpusDecoderCreate = unsafe extern "C" fn(i32, i32, *mut i32) -> *mut c_void;
type FnOpusDecode = unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut i16, i32, i32) -> i32;
type FnOpusDecoderDestroy = unsafe extern "C" fn(*mut c_void);

struct OpusLib {
	_library: Library,
	create: FnOpusDecoderCreate,
	decode: FnOpusDecode,
	destroy: FnOpusDecoderDestroy,
}

impl OpusLib {
	fn open(path: &std::path::Path) -> Option<Self> {
		// Safety: libopus の公開 C ABI と同じ型で解決し、関数ポインタと一緒に
		// Library を保持してデコーダより先にアンロードされないようにする。
		unsafe {
			let lib = Library::new(path).ok()?;
			Some(Self {
				create: *lib.get(b"opus_decoder_create").ok()?,
				decode: *lib.get(b"opus_decode").ok()?,
				destroy: *lib.get(b"opus_decoder_destroy").ok()?,
				_library: lib,
			})
		}
	}
}

fn load_lib() -> Option<&'static OpusLib> {
	static LIB: OnceLock<Option<OpusLib>> = OnceLock::new();
	LIB.get_or_init(|| {
		#[cfg(target_os = "linux")]
		let names = ["libopus.so.0", "libopus.so"];
		#[cfg(target_os = "macos")]
		let names = [
			"/opt/homebrew/lib/libopus.0.dylib",
			"/usr/local/lib/libopus.0.dylib",
			"/opt/local/lib/libopus.0.dylib",
		];
		#[cfg(unix)]
		{
			names.iter().find_map(|name| OpusLib::open(name.as_ref()))
		}
		#[cfg(windows)]
		{
			// カレントディレクトリや音源フォルダ内の DLL は検索しない。
			let exe = std::env::current_exe().ok()?;
			let dir = exe.parent()?;
			["opus.dll", "libopus-0.dll", "libopus.dll"]
				.iter()
				.find_map(|name| OpusLib::open(&dir.join(name)))
		}
	})
	.as_ref()
}

/// 実行環境に `libopus` が導入されているか確認する。
pub fn is_available() -> bool {
	load_lib().is_some()
}

pub struct OpusDecoder {
	lib: &'static OpusLib,
	state: *mut c_void,
}

unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
	pub fn new() -> Option<Self> {
		let lib = load_lib()?;
		let mut err = 0i32;
		let state = unsafe { (lib.create)(OPUS_SAMPLE_RATE, OPUS_CHANNELS, &mut err) };
		if state.is_null() || err != 0 {
			return None;
		}
		Some(Self { lib, state })
	}

	/// 1つの Opus パケットを 48kHz ステレオ S16LE PCM へデコードし、出力フレーム数（サンプル/ch）を返す。
	pub fn decode(&mut self, packet: &[u8], out_pcm: &mut [i16]) -> Option<usize> {
		let max_frames = (out_pcm.len() / OPUS_CHANNELS as usize).min(MAX_FRAME_SAMPLES) as i32;
		let n = unsafe {
			(self.lib.decode)(
				self.state,
				packet.as_ptr(),
				packet.len() as i32,
				out_pcm.as_mut_ptr(),
				max_frames,
				0,
			)
		};
		if n > 0 { Some(n as usize) } else { None }
	}
}

impl Drop for OpusDecoder {
	fn drop(&mut self) {
		unsafe {
			(self.lib.destroy)(self.state);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn opus_decoder_initializes_when_library_present() {
		if is_available() {
			let dec = OpusDecoder::new();
			assert!(dec.is_some());
		}
	}
}
