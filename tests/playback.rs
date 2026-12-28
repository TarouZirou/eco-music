//! 音声デバイスを使う明示実行用テスト。配信サイトの通信や既存の音源は不要。
#![cfg(any(target_os = "macos", windows))]

use eco_music::{EcoEvent, audio::AudioEngine, extract, settings::RepeatMode};
use std::process::Command;
use std::sync::{Arc, atomic::AtomicBool, mpsc};
use std::time::{Duration, Instant};

#[test]
#[ignore = "既定の出力デバイスと ffmpeg / ffprobe が必要"]
fn plays_local_queue_through_default_device() {
	let dir = std::env::temp_dir().join(format!("eco-音楽 {}", rand::random::<u64>()));
	std::fs::create_dir(&dir).unwrap();
	for file in ["01 無音.wav", "02 無音.webm"] {
		let status = Command::new("ffmpeg")
			.args([
				"-nostdin",
				"-v",
				"error",
				"-f",
				"lavfi",
				"-i",
				"anullsrc=r=48000:cl=stereo",
				"-t",
				"0.5",
			])
			.arg(dir.join(file))
			.status()
			.unwrap();
		assert!(status.success());
	}

	let source = extract::load_source(dir.to_str().unwrap(), &AtomicBool::new(false)).unwrap();
	assert_eq!(source.tracks.len(), 2);
	let (tx, rx) = mpsc::channel();
	let mut engine = AudioEngine::start(tx, Arc::new(|| {}), 0.0);
	let start = Instant::now();
	engine.load_queue(source.tracks, 0, RepeatMode::Off);
	let mut loaded = 0;
	let mut duration = 0.0;
	loop {
		let event = rx
			.recv_timeout(Duration::from_secs(10))
			.expect("playback timeout");
		let EcoEvent::Mpv(value) = event else {
			panic!("{event:?}")
		};
		match value["event"].as_str() {
			Some("end-file") if value["reason"] == "error" => panic!("playback error"),
			Some("file-loaded") => {
				assert!((0.45..0.55).contains(&duration));
				loaded += 1;
			}
			Some("property-change") if value["name"] == "duration" => {
				// ffprobe と WebM デマルチプレクサの両方が通知する場合がある。
				duration = value["data"].as_f64().unwrap();
			}
			Some("idle") => break,
			_ => {}
		}
		assert!(start.elapsed() < Duration::from_secs(15));
	}
	engine.close();
	std::fs::remove_dir_all(dir).unwrap();
	assert_eq!(loaded, 2);
	assert!(start.elapsed() >= Duration::from_millis(800));
}
