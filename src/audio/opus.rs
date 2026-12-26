//! `libopus.so.0` の動的ロード（`dlopen`）による省メモリ Opus デコーダ。
//!
//! ビルド時のCライブラリ依存を増やさず、実行時メモリ増加も約 236 KiB RSS に抑える。

use std::ffi::c_void;
use std::sync::OnceLock;

pub const OPUS_SAMPLE_RATE: i32 = 48_000;
pub const OPUS_CHANNELS: i32 = 2;
/// 48kHz Opus 1フレームの最大サンプル数（120ms）。
pub const MAX_FRAME_SAMPLES: usize = 5760;

type FnOpusDecoderCreate = unsafe extern "C" fn(i32, i32, *mut i32) -> *mut c_void;
type FnOpusDecode =
	unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut i16, i32, i32) -> i32;
type FnOpusDecoderDestroy = unsafe extern "C" fn(*mut c_void);

struct OpusLib {
	create: FnOpusDecoderCreate,
	decode: FnOpusDecode,
	destroy: FnOpusDecoderDestroy,
}

unsafe impl Send for OpusLib {}
unsafe impl Sync for OpusLib {}

fn load_lib() -> Option<&'static OpusLib> {
	static LIB: OnceLock<Option<OpusLib>> = OnceLock::new();
	LIB.get_or_init(|| {
		for name in [c"libopus.so.0", c"libopus.so"] {
			let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
			if handle.is_null() {
				continue;
			}
			let create = unsafe { libc::dlsym(handle, c"opus_decoder_create".as_ptr()) };
			let decode = unsafe { libc::dlsym(handle, c"opus_decode".as_ptr()) };
			let destroy = unsafe { libc::dlsym(handle, c"opus_decoder_destroy".as_ptr()) };
			if !create.is_null() && !decode.is_null() && !destroy.is_null() {
				return Some(OpusLib {
					create: unsafe { std::mem::transmute::<*mut c_void, FnOpusDecoderCreate>(create) },
					decode: unsafe { std::mem::transmute::<*mut c_void, FnOpusDecode>(decode) },
					destroy: unsafe {
						std::mem::transmute::<*mut c_void, FnOpusDecoderDestroy>(destroy)
					},
				});
			}
			unsafe {
				libc::dlclose(handle);
			}
		}
		None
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
