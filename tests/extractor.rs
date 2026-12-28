//! 外部ツールの起動エラー、キャンセルとタイムアウトを各 OS で確認する。

use eco_music::extract::{ExtractError, run_extractor};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn sleeping_extractor() -> Command {
	#[cfg(unix)]
	let mut cmd = Command::new("sleep");
	#[cfg(unix)]
	cmd.arg("10");
	#[cfg(windows)]
	let mut cmd = Command::new("ping.exe");
	#[cfg(windows)]
	cmd.args(["-n", "10", "127.0.0.1"]);
	cmd.stdin(Stdio::null());
	cmd
}

#[test]
fn cancel_stops_extractor_child() {
	let cancel = AtomicBool::new(true);
	let before = Instant::now();
	let mut cmd = sleeping_extractor();
	let result = run_extractor(&mut cmd, &cancel, Duration::from_secs(30));
	assert!(
		matches!(result, Err(ExtractError::Cancelled)),
		"expected Cancelled, got {result:?}"
	);
	assert!(before.elapsed() < Duration::from_secs(3));
}

#[test]
fn timeout_kills_extractor_child() {
	let cancel = AtomicBool::new(false);
	let mut cmd = sleeping_extractor();
	let before = Instant::now();
	let result = run_extractor(&mut cmd, &cancel, Duration::from_millis(300));
	assert!(before.elapsed() < Duration::from_secs(3));
	assert!(
		matches!(result, Err(ExtractError::Timeout)),
		"expected Timeout, got {result:?}"
	);
}

#[test]
fn missing_binary_reports_notfound() {
	let cancel = AtomicBool::new(false);
	let mut cmd = Command::new("eco-music-nonexistent-binary");
	let result = run_extractor(&mut cmd, &cancel, Duration::from_secs(5));
	assert!(matches!(result, Err(ExtractError::NotFound)));
}

#[cfg(windows)]
#[test]
fn timeout_closes_pipes_inherited_by_windows_descendants() {
	let mut cmd = Command::new("cmd.exe");
	cmd.args(["/D", "/C", "ping.exe -n 10 127.0.0.1 >NUL"]);
	let before = Instant::now();
	let result = run_extractor(
		&mut cmd,
		&AtomicBool::new(false),
		Duration::from_millis(500),
	);
	assert!(matches!(result, Err(ExtractError::Timeout)));
	assert!(before.elapsed() < Duration::from_secs(3));
}
