//! 設定とブックマークを同じディレクトリの一時ファイルから原子的に置換する。

use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub(crate) fn save_json(
	path: &Path,
	kind: &str,
	value: &(impl Serialize + ?Sized),
) -> io::Result<()> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	let json = serde_json::to_string_pretty(value)
		.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
	let mut options = OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	options.mode(0o600);

	let (tmp, mut file) = loop {
		let tmp = path.with_file_name(format!(".eco-{kind}-{:032x}.tmp", rand::random::<u128>()));
		match options.open(&tmp) {
			Ok(file) => break (tmp, file),
			Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
			Err(e) => return Err(e),
		}
	};
	let written = file.write_all(json.as_bytes());
	// Windows でも置換・失敗時の削除の前にハンドルを閉じる。
	drop(file);
	let result = written.and_then(|()| replace(&tmp, path));
	if result.is_err() {
		let _ = fs::remove_file(&tmp);
	}
	result
}

fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
	// Windows では別の読み手がファイルを開いている間だけ置換を拒否される場合がある。
	// 既存のファイルは削除せず、アクセス拒否・共有違反のみ短時間リトライする。
	#[cfg(windows)]
	for ms in [1, 2, 4, 8, 16, 32] {
		match fs::rename(tmp, path) {
			Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => {
				std::thread::sleep(std::time::Duration::from_millis(ms));
			}
			result => return result,
		}
	}
	fs::rename(tmp, path)
}
