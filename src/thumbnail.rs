//! 再生中動画のサムネイル取得・デコード・縮小（省メモリ・ディスク非保存）。
//!
//! - ネットワーク取得は単発の `curl` に委譲し、アプリ本体にTLS/HTTPスタックや証明書ストアを常駐させない。
//! - JPEGデコードは `zune-jpeg` で行い、表示解像度（最大160x90、約57KiB RGBA）へ縮小してからUIへ渡す。
//! - 保持するサムネイルは常に再生中の1枚のみ。停止・曲切替時に即時解放する。

use crate::urls;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// サムネイル表示用の最大ピクセル寸法（16:9・最大約57KiB RGBA）。
pub const THUMB_MAX_WIDTH: usize = 160;
pub const THUMB_MAX_HEIGHT: usize = 90;

/// ダウンロード上限（512 KiB）。mqdefault.jpg は通常 8〜25 KiB。
const MAX_DOWNLOAD_BYTES: usize = 512 * 1024;
/// デコード後の安全上限（展開爆弾防止）。
const MAX_DECODE_DIMENSION: usize = 2048;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
	pub width: usize,
	pub height: usize,
	pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThumbnailError {
	InvalidId,
	Cancelled,
	FetchFailed,
	TooLarge,
	DecodeFailed,
}

/// 動画IDからYouTubeサムネイル（mqdefault.jpg）を取得し、縮小済みRGBA画像を返す。
pub fn fetch_thumbnail(video_id: &str, cancel: &AtomicBool) -> Result<DecodedImage, ThumbnailError> {
	let url = urls::thumbnail_url(video_id).ok_or(ThumbnailError::InvalidId)?;
	fetch_thumbnail_source(&url, cancel)
}

/// 任意の HTTPS サムネイル URL またはローカル画像ファイルパスから縮小済み RGBA 画像を返す。
pub fn fetch_thumbnail_source(
	source: &str,
	cancel: &AtomicBool,
) -> Result<DecodedImage, ThumbnailError> {
	if cancel.load(Ordering::Relaxed) {
		return Err(ThumbnailError::Cancelled);
	}
	let bytes = if urls::is_safe_https_url(source) {
		download_https_bytes(source, cancel)?
	} else {
		let p = std::path::Path::new(source);
		if p.is_file() {
			let meta = std::fs::metadata(p).map_err(|_| ThumbnailError::FetchFailed)?;
			if meta.len() == 0 || meta.len() > (MAX_DOWNLOAD_BYTES * 4) as u64 {
				return Err(ThumbnailError::TooLarge);
			}
			std::fs::read(p).map_err(|_| ThumbnailError::FetchFailed)?
		} else {
			return Err(ThumbnailError::InvalidId);
		}
	};
	if cancel.load(Ordering::Relaxed) {
		return Err(ThumbnailError::Cancelled);
	}
	decode_and_resize_jpeg(&bytes, THUMB_MAX_WIDTH, THUMB_MAX_HEIGHT)
}

fn download_https_bytes(url: &str, cancel: &AtomicBool) -> Result<Vec<u8>, ThumbnailError> {
	let mut cmd = Command::new("curl");
	cmd
		.args([
			"--silent",
			"-L",
			"--fail",
			"--proto",
			"=https",
			"--max-redirs",
			"5",
			"--max-time",
			"10",
			"--max-filesize",
			"524288",
			"--",
			url,
		])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.process_group(0);

	let mut child = cmd.spawn().map_err(|_| ThumbnailError::FetchFailed)?;
	let stdout_pipe = child.stdout.take().ok_or(ThumbnailError::FetchFailed)?;

	let reader = std::thread::spawn(move || {
		let mut buf = Vec::with_capacity(24 * 1024);
		let mut limited = stdout_pipe.take((MAX_DOWNLOAD_BYTES + 1) as u64);
		let _ = limited.read_to_end(&mut buf);
		buf
	});

	let deadline = Instant::now() + FETCH_TIMEOUT;
	let pid = child.id() as libc::pid_t;
	let status = loop {
		if cancel.load(Ordering::Relaxed) {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = reader.join();
			return Err(ThumbnailError::Cancelled);
		}
		match child.try_wait() {
			Ok(Some(st)) if reader.is_finished() => break st,
			Ok(Some(_)) | Ok(None) => {}
			Err(_) => {
				unsafe {
					libc::kill(-pid, libc::SIGKILL);
				}
				let _ = child.wait();
				let _ = reader.join();
				return Err(ThumbnailError::FetchFailed);
			}
		}
		if Instant::now() >= deadline {
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
			let _ = child.wait();
			let _ = reader.join();
			return Err(ThumbnailError::FetchFailed);
		}
		std::thread::sleep(Duration::from_millis(20));
	};

	let bytes = reader.join().map_err(|_| ThumbnailError::FetchFailed)?;
	if bytes.len() > MAX_DOWNLOAD_BYTES {
		return Err(ThumbnailError::TooLarge);
	}
	if !status.success() || bytes.is_empty() {
		return Err(ThumbnailError::FetchFailed);
	}
	Ok(bytes)
}

/// JPEGバイト列をRGBAへデコードし、`max_w x max_h` 以内に縦横比を保って縮小する。
pub fn decode_and_resize_jpeg(
	bytes: &[u8],
	max_w: usize,
	max_h: usize,
) -> Result<DecodedImage, ThumbnailError> {
	if bytes.is_empty() || bytes.len() > MAX_DOWNLOAD_BYTES * 4 {
		return Err(ThumbnailError::TooLarge);
	}
	let options = DecoderOptions::default()
		.jpeg_set_out_colorspace(ColorSpace::RGBA)
		.set_max_width(MAX_DECODE_DIMENSION)
		.set_max_height(MAX_DECODE_DIMENSION);
	let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
	let rgba = decoder.decode().map_err(|_| ThumbnailError::DecodeFailed)?;
	let (w, h) = decoder.dimensions().ok_or(ThumbnailError::DecodeFailed)?;
	if w == 0 || h == 0 || w > MAX_DECODE_DIMENSION || h > MAX_DECODE_DIMENSION {
		return Err(ThumbnailError::DecodeFailed);
	}
	if rgba.len() != w * h * 4 {
		return Err(ThumbnailError::DecodeFailed);
	}
	if w <= max_w && h <= max_h {
		return Ok(DecodedImage {
			width: w,
			height: h,
			rgba,
		});
	}
	let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
	let dst_w = ((w as f64 * scale).round() as usize).clamp(1, max_w);
	let dst_h = ((h as f64 * scale).round() as usize).clamp(1, max_h);
	let resized = resize_rgba_box(&rgba, w, h, dst_w, dst_h);
	Ok(DecodedImage {
		width: dst_w,
		height: dst_h,
		rgba: resized,
	})
}

/// 面積平均（ボックスフィルタ）による軽量・高画質なRGBA縮小。
fn resize_rgba_box(src: &[u8], src_w: usize, src_h: usize, dst_w: usize, dst_h: usize) -> Vec<u8> {
	let mut out = vec![0u8; dst_w * dst_h * 4];
	let sx_ratio = src_w as f32 / dst_w as f32;
	let sy_ratio = src_h as f32 / dst_h as f32;
	for dy in 0..dst_h {
		let y0 = (dy as f32 * sy_ratio).floor() as usize;
		let y1 = (((dy + 1) as f32 * sy_ratio).ceil() as usize).clamp(y0 + 1, src_h);
		for dx in 0..dst_w {
			let x0 = (dx as f32 * sx_ratio).floor() as usize;
			let x1 = (((dx + 1) as f32 * sx_ratio).ceil() as usize).clamp(x0 + 1, src_w);
			let mut r = 0u32;
			let mut g = 0u32;
			let mut b = 0u32;
			let mut a = 0u32;
			let mut count = 0u32;
			for sy in y0..y1 {
				let row = sy * src_w * 4;
				for sx in x0..x1 {
					let idx = row + sx * 4;
					r += src[idx] as u32;
					g += src[idx + 1] as u32;
					b += src[idx + 2] as u32;
					a += src[idx + 3] as u32;
					count += 1;
				}
			}
			let dst_idx = (dy * dst_w + dx) * 4;
			out[dst_idx] = (r / count) as u8;
			out[dst_idx + 1] = (g / count) as u8;
			out[dst_idx + 2] = (b / count) as u8;
			out[dst_idx + 3] = (a / count) as u8;
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rejects_invalid_id_and_corrupt_jpeg() {
		assert_eq!(
			fetch_thumbnail("../bad", &AtomicBool::new(false)),
			Err(ThumbnailError::InvalidId)
		);
		assert_eq!(
			fetch_thumbnail("abcdefghijk", &AtomicBool::new(true)),
			Err(ThumbnailError::Cancelled)
		);
		assert_eq!(
			decode_and_resize_jpeg(b"not a jpeg", 160, 90),
			Err(ThumbnailError::DecodeFailed)
		);
		assert_eq!(
			decode_and_resize_jpeg(&[], 160, 90),
			Err(ThumbnailError::TooLarge)
		);
	}

	#[test]
	fn box_resize_preserves_uniform_color_and_bounds() {
		let mut src = vec![0u8; 320 * 180 * 4];
		for px in src.as_chunks_mut::<4>().0 {
			*px = [20, 140, 220, 255];
		}
		let dst = resize_rgba_box(&src, 320, 180, 160, 90);
		assert_eq!(dst.len(), 160 * 90 * 4);
		assert_eq!(&dst[0..4], &[20, 140, 220, 255]);
		assert_eq!(&dst[dst.len() - 4..], &[20, 140, 220, 255]);
	}

	#[test]
	fn decodes_real_jpeg_and_downscales_to_160x90() {
		// Minimal valid 1x1 JPEG (solid red-ish pixel)
		const TINY_JPEG: &[u8] = &[
			0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
			0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x03, 0x02, 0x02, 0x03, 0x02,
			0x02, 0x03, 0x03, 0x03, 0x03, 0x04, 0x03, 0x03, 0x04, 0x05, 0x08, 0x05, 0x05, 0x04, 0x04,
			0x05, 0x0a, 0x07, 0x07, 0x06, 0x08, 0x0c, 0x0a, 0x0c, 0x0c, 0x0b, 0x0a, 0x0b, 0x0b, 0x0d,
			0x0e, 0x12, 0x10, 0x0d, 0x0e, 0x11, 0x0e, 0x0b, 0x0b, 0x10, 0x16, 0x10, 0x11, 0x13, 0x14,
			0x15, 0x15, 0x15, 0x0c, 0x0f, 0x17, 0x18, 0x16, 0x14, 0x18, 0x12, 0x14, 0x15, 0x14, 0xff,
			0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00,
			0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x09, 0xff, 0xc4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08,
			0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0xd2, 0xcf, 0x20, 0xff, 0xd9,
		];
		let img = decode_and_resize_jpeg(TINY_JPEG, 160, 90).unwrap();
		assert_eq!((img.width, img.height), (1, 1));
		assert_eq!(img.rgba.len(), 4);
		assert_eq!(img.rgba[3], 255);
	}
}
