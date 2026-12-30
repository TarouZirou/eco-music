//! Pure-Rust ストリーミング EBML / WebM (Matroska) 音声デマルチプレクサ。
//!
//! YouTube の WebM/Opus 音声ストリーム（itag 249/250/251）を外部デマルチプレクサなしで
//! 1フレームずつ低メモリ解析し、Opus パケットと再生位置（秒）を取り出す。

use std::io::{self, Read};

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const ID_DURATION: u32 = 0x4489;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_TRACK_NUMBER: u32 = 0xD7;
const ID_TRACK_TYPE: u32 = 0x83;
const ID_CODEC_ID: u32 = 0x86;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_CLUSTER_TIMESTAMP: u32 = 0xE7;
const ID_SIMPLE_BLOCK: u32 = 0xA3;
const ID_BLOCK_GROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;

const TRACK_TYPE_AUDIO: u64 = 2;
const MAX_BLOCK_BYTES: usize = 256 * 1024;
const MAX_META_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct AudioFrame {
	pub timestamp_secs: f64,
	pub data: Vec<u8>,
}

pub struct WebmDemuxer<R: Read> {
	reader: R,
	timestamp_scale_ns: u64,
	pub duration_secs: Option<f64>,
	audio_track_number: Option<u64>,
	pub is_opus: bool,
	cluster_timestamp: u64,
	pending_frames: Vec<AudioFrame>,
	block_buf: Vec<u8>,
}

impl<R: Read> WebmDemuxer<R> {
	pub fn new(reader: R) -> Self {
		Self {
			reader,
			timestamp_scale_ns: 1_000_000, // Matroska 既定: 1ms
			duration_secs: None,
			audio_track_number: None,
			is_opus: false,
			cluster_timestamp: 0,
			pending_frames: Vec::new(),
			block_buf: Vec::with_capacity(2048),
		}
	}

	/// シーク先の途中バイト位置からデコードを再開するための初期化。
	pub fn with_seek_params(
		reader: R,
		timestamp_scale_ns: u64,
		audio_track_number: Option<u64>,
	) -> Self {
		Self {
			reader,
			timestamp_scale_ns: if timestamp_scale_ns > 0 {
				timestamp_scale_ns
			} else {
				1_000_000
			},
			duration_secs: None,
			audio_track_number,
			is_opus: true,
			cluster_timestamp: 0,
			pending_frames: Vec::new(),
			block_buf: Vec::with_capacity(2048),
		}
	}

	#[inline]
	pub fn timestamp_scale_ns(&self) -> u64 {
		self.timestamp_scale_ns
	}

	#[inline]
	pub fn audio_track_number(&self) -> Option<u64> {
		self.audio_track_number
	}

	/// 任意バイト位置から次の WebM Cluster (`0x1F 0x43 0xB6 0x75`) 境界へ同期し、
	/// Cluster のサイズ VINT を読み飛ばして子要素先頭へ合わせる。
	pub fn sync_to_next_cluster(&mut self) -> io::Result<bool> {
		const PATTERN: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
		let mut window = [0u8; 4];
		let mut filled = 0usize;
		loop {
			let Some(b) = read_byte(&mut self.reader)? else {
				return Ok(false);
			};
			if filled < 4 {
				window[filled] = b;
				filled += 1;
			} else {
				window.rotate_left(1);
				window[3] = b;
			}
			if filled == 4 && window == PATTERN {
				// Cluster のサイズ VINT を読み飛ばす（不正値ならさらに次の同期点を探す）
				let Some(first) = read_byte(&mut self.reader)? else {
					return Ok(false);
				};
				if first == 0 {
					continue;
				}
				let size_len = first.leading_zeros() as usize + 1;
				if size_len > 8 {
					continue;
				}
				for _ in 1..size_len {
					if read_byte(&mut self.reader)?.is_none() {
						return Ok(false);
					}
				}
				return Ok(true);
			}
		}
	}

	/// 次の Opus 音声フレームを読み出す。ストリーム終端なら `Ok(None)`。
	pub fn next_frame(&mut self) -> io::Result<Option<AudioFrame>> {
		loop {
			if let Some(frame) = self.pending_frames.pop() {
				return Ok(Some(frame));
			}
			let Some((id, size)) = read_element_header(&mut self.reader)? else {
				return Ok(None);
			};
			match id {
				ID_SEGMENT | ID_CLUSTER | ID_BLOCK_GROUP => {
					// マスターコンテナ: 子要素をそのまま順次読み進める
				}
				ID_INFO => {
					if let Some(len) = size {
						self.parse_info(len)?;
					}
				}
				ID_TRACKS => {
					if let Some(len) = size {
						self.parse_tracks(len)?;
					}
				}
				ID_CLUSTER_TIMESTAMP => {
					if let Some(len) = size {
						self.cluster_timestamp = read_uint_payload(&mut self.reader, len)?;
					}
				}
				ID_SIMPLE_BLOCK | ID_BLOCK => {
					if let Some(len) = size {
						self.parse_block(len)?;
					}
				}
				ID_EBML => {
					if let Some(len) = size {
						skip_bytes(&mut self.reader, len)?;
					}
				}
				_ => {
					if let Some(len) = size {
						skip_bytes(&mut self.reader, len)?;
					}
				}
			}
		}
	}

	fn parse_info(&mut self, len: u64) -> io::Result<()> {
		if len > MAX_META_BYTES as u64 {
			return skip_bytes(&mut self.reader, len);
		}
		let mut buf = vec![0u8; len as usize];
		self.reader.read_exact(&mut buf)?;
		let mut cur = &buf[..];
		let mut raw_duration: Option<f64> = None;
		while !cur.is_empty() {
			let Some((id, Some(sz))) = read_element_header(&mut cur)? else {
				break;
			};
			let sz = sz as usize;
			if sz > cur.len() {
				break;
			}
			let payload = &cur[..sz];
			cur = &cur[sz..];
			match id {
				ID_TIMESTAMP_SCALE => {
					if let Some(v) = decode_uint(payload)
						&& v > 0
					{
						self.timestamp_scale_ns = v;
					}
				}
				ID_DURATION => {
					raw_duration = decode_float(payload);
				}
				_ => {}
			}
		}
		if let Some(d) = raw_duration
			&& d.is_finite()
			&& d > 0.0
		{
			let secs = d * (self.timestamp_scale_ns as f64) / 1_000_000_000.0;
			if secs.is_finite() && secs > 0.0 {
				self.duration_secs = Some(secs);
			}
		}
		Ok(())
	}

	fn parse_tracks(&mut self, len: u64) -> io::Result<()> {
		if len > MAX_META_BYTES as u64 {
			return skip_bytes(&mut self.reader, len);
		}
		let mut buf = vec![0u8; len as usize];
		self.reader.read_exact(&mut buf)?;
		let mut cur = &buf[..];
		while !cur.is_empty() {
			let Some((id, Some(sz))) = read_element_header(&mut cur)? else {
				break;
			};
			let sz = sz as usize;
			if sz > cur.len() {
				break;
			}
			let payload = &cur[..sz];
			cur = &cur[sz..];
			if id == ID_TRACK_ENTRY {
				self.parse_track_entry(payload);
			}
		}
		Ok(())
	}

	fn parse_track_entry(&mut self, mut cur: &[u8]) {
		let mut track_num = None;
		let mut track_type = None;
		let mut codec_id = None;
		while !cur.is_empty() {
			let Ok(Some((id, Some(sz)))) = read_element_header(&mut cur) else {
				break;
			};
			let sz = sz as usize;
			if sz > cur.len() {
				break;
			}
			let payload = &cur[..sz];
			cur = &cur[sz..];
			match id {
				ID_TRACK_NUMBER => track_num = decode_uint(payload),
				ID_TRACK_TYPE => track_type = decode_uint(payload),
				ID_CODEC_ID => {
					codec_id = std::str::from_utf8(payload).ok().map(str::to_owned);
				}
				_ => {}
			}
		}
		if track_type == Some(TRACK_TYPE_AUDIO) {
			self.audio_track_number = track_num.or(Some(1));
			if codec_id.as_deref() == Some("A_OPUS") {
				self.is_opus = true;
			}
		}
	}

	fn parse_block(&mut self, len: u64) -> io::Result<()> {
		if len == 0 || len > MAX_BLOCK_BYTES as u64 {
			return skip_bytes(&mut self.reader, len);
		}
		self.block_buf.resize(len as usize, 0);
		self.reader.read_exact(&mut self.block_buf)?;

		let mut cur = &self.block_buf[..];
		let Some(track_num) = read_vint_value_slice(&mut cur) else {
			return Ok(());
		};
		if let Some(expected) = self.audio_track_number
			&& track_num != expected
		{
			return Ok(());
		}
		if cur.len() < 3 {
			return Ok(());
		}
		let rel_ts = i16::from_be_bytes([cur[0], cur[1]]) as i64;
		let flags = cur[2];
		cur = &cur[3..];
		let abs_ts = self.cluster_timestamp.saturating_add_signed(rel_ts) as f64;
		let timestamp_secs = abs_ts * (self.timestamp_scale_ns as f64) / 1_000_000_000.0;

		let lacing = (flags >> 1) & 0x03;
		match lacing {
			0 => {
				if !cur.is_empty() {
					self.pending_frames.push(AudioFrame {
						timestamp_secs,
						data: cur.to_vec(),
					});
				}
			}
			1 => {
				// Xiph lacing
				if cur.is_empty() {
					return Ok(());
				}
				let count = cur[0] as usize + 1;
				cur = &cur[1..];
				let mut sizes = Vec::with_capacity(count);
				let mut used = 0usize;
				for _ in 0..count - 1 {
					let mut s = 0usize;
					while let Some((&b, rest)) = cur.split_first() {
						cur = rest;
						s = match s.checked_add(b as usize) {
							Some(v) => v,
							None => return Ok(()),
						};
						if b != 255 {
							break;
						}
					}
					used = match used.checked_add(s) {
						Some(v) if v <= cur.len() => v,
						_ => return Ok(()),
					};
					sizes.push(s);
				}
				if used <= cur.len() {
					sizes.push(cur.len() - used);
					push_laced_frames(&mut self.pending_frames, cur, &sizes, timestamp_secs);
				}
			}
			2 => {
				// Fixed-size lacing
				if cur.is_empty() {
					return Ok(());
				}
				let count = cur[0] as usize + 1;
				cur = &cur[1..];
				if count > 0 && cur.len().is_multiple_of(count) {
					let frame_len = cur.len() / count;
					let sizes = vec![frame_len; count];
					push_laced_frames(&mut self.pending_frames, cur, &sizes, timestamp_secs);
				}
			}
			3 => {
				// EBML lacing
				if cur.is_empty() {
					return Ok(());
				}
				let count = cur[0] as usize + 1;
				cur = &cur[1..];
				let Some(first) = read_vint_value_slice(&mut cur) else {
					return Ok(());
				};
				let Ok(first_sz) = usize::try_from(first) else {
					return Ok(());
				};
				let mut sizes = Vec::with_capacity(count);
				let Ok(mut prev) = i64::try_from(first) else {
					return Ok(());
				};
				let mut used = first_sz;
				if used > cur.len() {
					return Ok(());
				}
				sizes.push(first_sz);
				for _ in 1..count - 1 {
					let Some(delta) = read_signed_vint_slice(&mut cur) else {
						return Ok(());
					};
					let Some(next) = prev.checked_add(delta) else {
						return Ok(());
					};
					if next < 0 {
						return Ok(());
					}
					let Ok(next_sz) = usize::try_from(next) else {
						return Ok(());
					};
					used = match used.checked_add(next_sz) {
						Some(v) if v <= cur.len() => v,
						_ => return Ok(()),
					};
					prev = next;
					sizes.push(next_sz);
				}
				if used <= cur.len() {
					sizes.push(cur.len() - used);
					push_laced_frames(&mut self.pending_frames, cur, &sizes, timestamp_secs);
				}
			}
			_ => {}
		}
		Ok(())
	}
}

fn push_laced_frames(
	pending: &mut Vec<AudioFrame>,
	mut data: &[u8],
	sizes: &[usize],
	timestamp_secs: f64,
) {
	let mut frames = Vec::with_capacity(sizes.len());
	for &sz in sizes {
		if sz > data.len() {
			break;
		}
		frames.push(AudioFrame {
			timestamp_secs,
			data: data[..sz].to_vec(),
		});
		data = &data[sz..];
	}
	// `pop()` で先頭から取り出せるよう逆順で積む
	for frame in frames.into_iter().rev() {
		pending.push(frame);
	}
}

fn read_byte<R: Read>(r: &mut R) -> io::Result<Option<u8>> {
	let mut b = [0u8; 1];
	match r.read(&mut b) {
		Ok(0) => Ok(None),
		Ok(_) => Ok(Some(b[0])),
		Err(e) if e.kind() == io::ErrorKind::Interrupted => read_byte(r),
		Err(e) => Err(e),
	}
}

fn read_element_header<R: Read>(r: &mut R) -> io::Result<Option<(u32, Option<u64>)>> {
	let Some(first) = read_byte(r)? else {
		return Ok(None);
	};
	if first == 0 {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid EBML ID"));
	}
	let id_len = first.leading_zeros() as usize + 1;
	if id_len > 4 {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			"EBML ID too long",
		));
	}
	let mut id = first as u32;
	for _ in 1..id_len {
		let Some(b) = read_byte(r)? else {
			return Ok(None);
		};
		id = (id << 8) | b as u32;
	}

	let Some(size_first) = read_byte(r)? else {
		return Ok(None);
	};
	if size_first == 0 {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			"invalid EBML size",
		));
	}
	let size_len = size_first.leading_zeros() as usize + 1;
	if size_len > 8 {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			"EBML size too long",
		));
	}
	let mask = if size_len == 8 { 0 } else { 0xFFu8 >> size_len };
	let mut val = (size_first & mask) as u64;
	let mut all_ones = (size_first & mask) == mask;
	for _ in 1..size_len {
		let Some(b) = read_byte(r)? else {
			return Ok(None);
		};
		if b != 0xFF {
			all_ones = false;
		}
		val = (val << 8) | b as u64;
	}
	let size = if all_ones { None } else { Some(val) };
	Ok(Some((id, size)))
}

fn read_vint_value_slice(cur: &mut &[u8]) -> Option<u64> {
	let (&first, mut rest) = cur.split_first()?;
	if first == 0 {
		return None;
	}
	let len = first.leading_zeros() as usize + 1;
	if len > 8 || rest.len() < len - 1 {
		return None;
	}
	let mask = if len == 8 { 0 } else { 0xFFu8 >> len };
	let mut val = (first & mask) as u64;
	for _ in 1..len {
		let (&b, next) = rest.split_first()?;
		val = (val << 8) | b as u64;
		rest = next;
	}
	*cur = rest;
	Some(val)
}

fn read_signed_vint_slice(cur: &mut &[u8]) -> Option<i64> {
	let first = *cur.first()?;
	if first == 0 {
		return None;
	}
	let len = first.leading_zeros() as usize + 1;
	let raw = read_vint_value_slice(cur)?;
	let bias = (1i64 << (7 * len - 1)) - 1;
	Some(raw as i64 - bias)
}

fn read_uint_payload<R: Read>(r: &mut R, len: u64) -> io::Result<u64> {
	if len > 8 {
		skip_bytes(r, len)?;
		return Ok(0);
	}
	let mut buf = [0u8; 8];
	r.read_exact(&mut buf[..len as usize])?;
	Ok(decode_uint(&buf[..len as usize]).unwrap_or(0))
}

fn decode_uint(bytes: &[u8]) -> Option<u64> {
	if bytes.is_empty() || bytes.len() > 8 {
		return None;
	}
	let mut v = 0u64;
	for &b in bytes {
		v = (v << 8) | b as u64;
	}
	Some(v)
}

fn decode_float(bytes: &[u8]) -> Option<f64> {
	match bytes.len() {
		4 => Some(f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64),
		8 => Some(f64::from_be_bytes([
			bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
		])),
		_ => None,
	}
}

fn skip_bytes<R: Read>(r: &mut R, mut remaining: u64) -> io::Result<()> {
	let mut discard = [0u8; 4096];
	while remaining > 0 {
		let chunk = remaining.min(discard.len() as u64) as usize;
		let n = r.read(&mut discard[..chunk])?;
		if n == 0 {
			return Ok(());
		}
		remaining -= n as u64;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
		let mut out = Vec::new();
		out.extend_from_slice(id);
		assert!(payload.len() < 127);
		out.push(0x80 | payload.len() as u8);
		out.extend_from_slice(payload);
		out
	}

	#[test]
	fn demuxes_minimal_webm_opus_stream() {
		let mut data = Vec::new();
		// EBML header
		data.extend(elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]));
		// Segment with unknown size
		data.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
		// Info: TimestampScale = 1_000_000, Duration = 12345.0 ms
		let mut info = Vec::new();
		info.extend(elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()));
		info.extend(elem(&[0x44, 0x89], &12345.0f64.to_be_bytes()));
		data.extend(elem(&[0x15, 0x49, 0xA9, 0x66], &info));
		// Tracks: Track 1 audio A_OPUS
		let mut te = Vec::new();
		te.extend(elem(&[0xD7], &[1]));
		te.extend(elem(&[0x83], &[2]));
		te.extend(elem(&[0x86], b"A_OPUS"));
		let tracks = elem(&[0xAE], &te);
		data.extend(elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks));
		// Cluster at 2000 ms with two SimpleBlocks (rel +0ms and +20ms)
		let mut cluster = Vec::new();
		cluster.extend(elem(&[0xE7], &2000u16.to_be_bytes()));
		cluster.extend(elem(&[0xA3], &[0x81, 0x00, 0x00, 0x80, 0xAA, 0xBB]));
		cluster.extend(elem(&[0xA3], &[0x81, 0x00, 0x14, 0x80, 0xCC, 0xDD, 0xEE]));
		data.extend(elem(&[0x1F, 0x43, 0xB6, 0x75], &cluster));

		let mut demux = WebmDemuxer::new(&data[..]);
		let f1 = demux.next_frame().unwrap().unwrap();
		assert!(demux.is_opus);
		assert!((demux.duration_secs.unwrap() - 12.345).abs() < 1e-6);
		assert!((f1.timestamp_secs - 2.0).abs() < 1e-6);
		assert_eq!(f1.data, vec![0xAA, 0xBB]);

		let f2 = demux.next_frame().unwrap().unwrap();
		assert!((f2.timestamp_secs - 2.02).abs() < 1e-6);
		assert_eq!(f2.data, vec![0xCC, 0xDD, 0xEE]);

		assert!(demux.next_frame().unwrap().is_none());
	}

	#[test]
	fn sync_to_next_cluster_recovers_mid_stream() {
		let mut data = vec![0x99u8; 37]; // arbitrary mid-cluster junk bytes
		let mut cluster = Vec::new();
		cluster.extend(elem(&[0xE7], &15000u16.to_be_bytes()));
		cluster.extend(elem(&[0xA3], &[0x81, 0x00, 0x00, 0x80, 0x11, 0x22]));
		data.extend(elem(&[0x1F, 0x43, 0xB6, 0x75], &cluster));

		let mut demux = WebmDemuxer::with_seek_params(&data[..], 1_000_000, Some(1));
		assert!(demux.sync_to_next_cluster().unwrap());
		let f = demux.next_frame().unwrap().unwrap();
		assert!((f.timestamp_secs - 15.0).abs() < 1e-6);
		assert_eq!(f.data, vec![0x11, 0x22]);
	}

	#[test]
	fn handles_malformed_timestamps_lacing_overflow_and_nonfinite_duration_without_panic() {
		// BUG-E6a: cluster_timestamp = i64::MAX + positive rel_ts must not panic
		let mut ts_data = Vec::new();
		ts_data.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75, 0xFF]);
		ts_data.extend_from_slice(&[0xE7, 0x88, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
		ts_data.extend_from_slice(&[0xA3, 0x85, 0x81, 0x00, 0x64, 0x00, 0xAA]);
		let mut d = WebmDemuxer::new(&ts_data[..]);
		let f = d.next_frame().unwrap().unwrap();
		assert!(f.timestamp_secs.is_finite() && f.timestamp_secs >= 0.0);

		// BUG-E6b: non-finite or negative Duration in Info must be ignored (None)
		for bad_val in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -10.0] {
			let mut info = Vec::new();
			info.extend_from_slice(&[0x44, 0x89, 0x88]);
			info.extend_from_slice(&bad_val.to_be_bytes());
			let mut data = Vec::new();
			data.extend_from_slice(&[0x15, 0x49, 0xA9, 0x66, 0x80 | info.len() as u8]);
			data.extend_from_slice(&info);
			let mut d = WebmDemuxer::new(&data[..]);
			let _ = d.next_frame();
			assert_eq!(d.duration_secs, None, "invalid duration {bad_val} must be ignored");
		}
	}
}
