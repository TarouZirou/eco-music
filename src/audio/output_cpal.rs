//! macOS (CoreAudio) / Windows (WASAPI) 向け PCM 出力。
//! 48 kHz・ステレオの入力を 200 ms 分だけ保持し、既定デバイスの形式に合わせる。

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const RATE: usize = 48_000;
const CAPACITY: usize = RATE / 5;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Buffer {
	frames: VecDeque<[i16; 2]>,
	phase: usize,
	playing_until: Option<Instant>,
	failed: bool,
}

impl Buffer {
	/// 出力コールバック間で位相を引き継ぎ、44.1 kHz 等でも丸め誤差の累積を防ぐ。
	fn render<T: SizedSample + FromSample<f32>>(
		&mut self,
		out: &mut [T],
		channels: usize,
		rate: usize,
	) -> usize {
		out.fill(T::EQUILIBRIUM);
		let mut written = 0;
		for frame in out.chunks_exact_mut(channels) {
			let Some(&a) = self.frames.front() else { break };
			let b = self.frames.get(1).copied().unwrap_or(a);
			let frac = self.phase as f32 / rate as f32;
			let sample = |i: usize| {
				let x = a[i] as f32;
				(x + (b[i] as f32 - x) * frac) / 32768.0
			};
			if channels == 1 {
				frame[0] = T::from_sample((sample(0) + sample(1)) * 0.5);
			} else {
				frame[0] = T::from_sample(sample(0));
				frame[1] = T::from_sample(sample(1));
			}
			written += 1;
			self.phase += RATE;
			while self.phase >= rate {
				self.phase -= rate;
				self.frames.pop_front();
			}
		}
		written
	}

	fn clear(&mut self) {
		self.frames.clear();
		self.phase = 0;
		self.playing_until = None;
	}
}

#[derive(Default)]
struct Shared {
	buffer: Mutex<Buffer>,
	space: Condvar,
}

impl Shared {
	/// デバイス切断などでコールバックが止まっても再生スレッドを待たせ続けない。
	fn wait_for_space(&self, count: usize) -> Option<std::sync::MutexGuard<'_, Buffer>> {
		let (buf, timeout) = self
			.space
			.wait_timeout_while(self.buffer.lock().ok()?, TIMEOUT, |buf| {
				!buf.failed && buf.frames.len() + count > CAPACITY
			})
			.ok()?;
		(!buf.failed && !timeout.timed_out()).then_some(buf)
	}
}

pub struct AudioSink {
	_stream: cpal::Stream,
	shared: Arc<Shared>,
}

impl AudioSink {
	pub fn open() -> Option<Self> {
		let device = cpal::default_host().default_output_device()?;
		let supported = device.default_output_config().ok()?;
		let config = supported.config();
		match supported.sample_format() {
			SampleFormat::F32 => Self::build::<f32>(&device, &config),
			SampleFormat::F64 => Self::build::<f64>(&device, &config),
			SampleFormat::I16 => Self::build::<i16>(&device, &config),
			SampleFormat::I32 => Self::build::<i32>(&device, &config),
			SampleFormat::U16 => Self::build::<u16>(&device, &config),
			_ => None,
		}
	}

	fn build<T: SizedSample + FromSample<f32>>(
		device: &cpal::Device,
		config: &cpal::StreamConfig,
	) -> Option<Self> {
		let channels = config.channels as usize;
		let rate = config.sample_rate.0 as usize;
		if channels == 0 || rate == 0 {
			return None;
		}
		let shared = Arc::new(Shared::default());
		shared.buffer.lock().ok()?.frames.reserve(CAPACITY);
		let audio = shared.clone();
		let error = shared.clone();
		let stream = device
			.build_output_stream(
				config,
				move |out: &mut [T], info| {
					// デバイス側ではメモリ確保もロック待ちも行わない。
					let Ok(mut buf) = audio.buffer.try_lock() else {
						out.fill(T::EQUILIBRIUM);
						return;
					};
					let written = buf.render(out, channels, rate);
					if written > 0 {
						let ts = info.timestamp();
						let latency = ts.playback.duration_since(&ts.callback).unwrap_or_default();
						let length = Duration::from_secs_f64(written as f64 / rate as f64);
						buf.playing_until = Some(Instant::now() + latency.min(TIMEOUT) + length);
						audio.space.notify_one();
					}
				},
				move |_| {
					if let Ok(mut buf) = error.buffer.lock() {
						buf.failed = true;
						error.space.notify_one();
					}
				},
				None,
			)
			.ok()?;
		stream.play().ok()?;
		Some(Self {
			_stream: stream,
			shared,
		})
	}

	pub fn write_frames(&mut self, pcm: &[i16], frames: usize) -> bool {
		if frames > pcm.len() / 2 {
			return false;
		}
		for chunk in pcm[..frames * 2].chunks(CAPACITY * 2) {
			let Some(mut buf) = self.shared.wait_for_space(chunk.len() / 2) else {
				return false;
			};
			buf.frames.extend(chunk.as_chunks::<2>().0.iter().copied());
		}
		true
	}

	/// キューが空になった時点では最後のブロックがまだデバイス上に残っている。
	pub fn drain(&mut self) {
		if let Some(mut buf) = self.shared.wait_for_space(CAPACITY) {
			let until = buf.playing_until;
			buf.clear();
			drop(buf);
			if let Some(until) = until {
				std::thread::sleep(until.saturating_duration_since(Instant::now()).min(TIMEOUT));
			}
		}
	}

	pub fn drop_buffered(&mut self) {
		if let Ok(mut buf) = self.shared.buffer.lock() {
			buf.clear();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	#[ignore = "既定の出力デバイスが必要"]
	fn default_device_plays_silence() {
		let mut sink = AudioSink::open().expect("default output device");
		// バッファ上限を超える無音を送り、実際にコールバックが消費することを確認。
		for _ in 0..15 {
			assert!(sink.write_frames(&[0; 1920], 960));
		}
		sink.drain();
		let buf = sink.shared.buffer.lock().unwrap();
		assert!(buf.frames.is_empty() && !buf.failed && buf.playing_until.is_none());
	}

	#[test]
	fn maps_channels_and_silences_underruns() {
		let mut buf = Buffer::default();
		buf.frames.extend([[-16384, 16384], [0, 16384]]);
		let mut surround = [1.0_f32; 6];
		assert_eq!(buf.render(&mut surround, 6, RATE), 1);
		assert_eq!(surround, [-0.5, 0.5, 0.0, 0.0, 0.0, 0.0]);
		let mut mono = [1.0_f32; 3];
		assert_eq!(buf.render(&mut mono, 1, RATE), 1);
		assert_eq!(mono, [0.25, 0.0, 0.0]);
	}

	#[test]
	fn resamples_across_callbacks_and_clears_on_stop() {
		let mut buf = Buffer::default();
		buf.frames.extend([[0, 0], [16384, 16384]]);
		let mut out = [0.0_f32; 3];
		assert_eq!(buf.render(&mut out, 1, 96_000), 3);
		assert_eq!(out, [0.0, 0.25, 0.5]);
		buf.clear();
		assert_eq!(buf.phase, 0);
		assert!(buf.frames.is_empty());
		buf.frames.resize(480, [0, 0]);
		let mut block = [0_i16; 200];
		assert_eq!(buf.render(&mut block, 1, 44_100), 200);
		assert_eq!(buf.render(&mut block, 1, 44_100), 200);
		assert_eq!(buf.render(&mut block, 1, 44_100), 41);
		assert!(buf.frames.is_empty());
	}
}
