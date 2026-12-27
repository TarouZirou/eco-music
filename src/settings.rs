//! ユーザー設定（表示言語・音量・シャッフル・リピートモード）の原子的永続化。

use crate::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// 4 段階リピートモード: `Off (No Repeat)` → `All (Repeat)` → `One (1曲リピート)` → `AbLoop (A-B リピート)` → `Off`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
	#[default]
	Off,
	All,
	One,
	AbLoop,
}

impl RepeatMode {
	#[inline]
	pub const fn next(self) -> Self {
		match self {
			Self::Off => Self::All,
			Self::All => Self::One,
			Self::One => Self::AbLoop,
			Self::AbLoop => Self::Off,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
	#[serde(default)]
	pub lang: Option<Lang>,
	#[serde(default = "default_volume")]
	pub volume: f32,
	#[serde(default = "default_shuffle")]
	pub shuffle: bool,
	#[serde(default)]
	pub repeat: RepeatMode,
}

fn default_volume() -> f32 {
	0.70
}

fn default_shuffle() -> bool {
	true
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			lang: None,
			volume: default_volume(),
			shuffle: default_shuffle(),
			repeat: RepeatMode::Off,
		}
	}
}

pub fn read(path: &Path) -> Settings {
	let Ok(raw) = fs::read_to_string(path) else {
		return Settings::default();
	};
	let mut s: Settings = serde_json::from_str(&raw).unwrap_or_default();
	if !s.volume.is_finite() {
		s.volume = default_volume();
	}
	s.volume = s.volume.clamp(0.0, 1.0);
	s
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	let json = serde_json::to_string_pretty(settings)
		.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
	let (tmp, mut file) = loop {
		let tmp = path.with_file_name(format!(
			".eco-settings-{:032x}.tmp",
			rand::random::<u128>()
		));
		match OpenOptions::new()
			.write(true)
			.create_new(true)
			.mode(0o600)
			.open(&tmp)
		{
			Ok(file) => break (tmp, file),
			Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
			Err(e) => return Err(e),
		}
	};
	let res = (|| {
		file.write_all(json.as_bytes())?;
		fs::rename(&tmp, path)
	})();
	if res.is_err() {
		let _ = fs::remove_file(&tmp);
	}
	res
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn repeat_mode_cycles_off_all_one_ab_off() {
		assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
		assert_eq!(RepeatMode::All.next(), RepeatMode::One);
		assert_eq!(RepeatMode::One.next(), RepeatMode::AbLoop);
		assert_eq!(RepeatMode::AbLoop.next(), RepeatMode::Off);
	}

	#[test]
	fn settings_roundtrip_and_clamps_volume() {
		let dir = std::env::temp_dir().join(format!("eco-settings-{}", rand::random::<u64>()));
		let path = dir.join("settings.json");
		let s = Settings {
			lang: Some(Lang::Ko),
			volume: 0.42,
			shuffle: false,
			repeat: RepeatMode::One,
		};
		save(&path, &s).unwrap();
		assert_eq!(read(&path), s);
		fs::write(&path, r#"{"volume": 5.0}"#).unwrap();
		assert_eq!(read(&path).volume, 1.0);
		fs::remove_dir_all(&dir).ok();
	}
}
