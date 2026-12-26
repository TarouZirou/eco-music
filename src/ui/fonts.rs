//! システムフォントの `mmap` 読み込みとページ解放管理。
//!
//! - `MAP_SHARED` + `PROT_READ` + `MADV_RANDOM` により、約 19 MiB の CJK フォントを
//!   ヒープへ複製せず共有ページキャッシュから参照する（`Private_Dirty` = 0 KiB）。
//! - フレーム描画後に `release_pages()`（`MADV_DONTNEED`）を呼ぶことで、
//!   ラスタライズ済みグリフをアトラスへ転送した後のフォントファイル RSS を 0 KiB へ落とす。
//!   未描画の文字が新たに必要になれば、カーネルが該当 4 KiB ページだけを透過的に再マップする。

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

struct MappedFont {
	ptr: *mut libc::c_void,
	len: usize,
}

// 読み取り専用マッピングのアドレスと長さのみ保持する
unsafe impl Send for MappedFont {}
unsafe impl Sync for MappedFont {}

#[derive(Default)]
pub struct FontStore {
	mappings: Vec<MappedFont>,
}

impl FontStore {
	/// システム標準の英数フォント（先頭）と CJK フォント（フォールバック）を `mmap` して登録する。
	pub fn install(ctx: &egui::Context) -> Self {
		let mut store = Self::default();
		let mut fonts = egui::FontDefinitions::empty();
		let mut order: Vec<String> = Vec::new();

		if let Some(latin_path) = find_latin_font()
			&& let Some(bytes) = store.mmap_font(&latin_path)
		{
			fonts
				.font_data
				.insert("eco-latin".into(), egui::FontData::from_static(bytes).into());
			order.push("eco-latin".into());
		}
		if let Some(cjk_path) = find_cjk_font()
			&& let Some(bytes) = store.mmap_font(&cjk_path)
		{
			fonts
				.font_data
				.insert("eco-cjk".into(), egui::FontData::from_static(bytes).into());
			order.push("eco-cjk".into());
		}
		if !order.is_empty() {
			fonts
				.families
				.insert(egui::FontFamily::Proportional, order.clone());
			fonts.families.insert(egui::FontFamily::Monospace, order);
			ctx.set_fonts(fonts);
		}
		store
	}

	/// プロセス RSS からフォントファイルのページテーブルエントリを解放する。
	/// 共有ファイルマッピングのためデータは失われず、必要なページのみ後で自動再読み込みされる。
	pub fn release_pages(&self) {
		for m in &self.mappings {
			unsafe {
				libc::madvise(m.ptr, m.len, libc::MADV_DONTNEED);
			}
		}
	}

	fn mmap_font(&mut self, path: &Path) -> Option<&'static [u8]> {
		let file = std::fs::File::open(path).ok()?;
		let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
		if len == 0 || len > 128 * 1024 * 1024 {
			return None;
		}
		let ptr = unsafe {
			libc::mmap(
				std::ptr::null_mut(),
				len,
				libc::PROT_READ,
				libc::MAP_SHARED,
				file.as_raw_fd(),
				0,
			)
		};
		if ptr == libc::MAP_FAILED {
			return None;
		}
		unsafe {
			libc::madvise(ptr, len, libc::MADV_RANDOM);
		}
		self.mappings.push(MappedFont { ptr, len });
		// Safety: 読み取り専用マッピングであり、プロセス終了まで munmap しない。
		Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) })
	}
}

fn find_latin_font() -> Option<PathBuf> {
	const CANDIDATES: [&str; 6] = [
		"/usr/share/fonts/TTF/DejaVuSans.ttf",
		"/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
		"/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
		"/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
		"/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
		"/usr/share/fonts/noto/NotoSans-Regular.ttf",
	];
	for path in CANDIDATES {
		if PathBuf::from(path).is_file() {
			return Some(PathBuf::from(path));
		}
	}
	None
}

fn find_cjk_font() -> Option<PathBuf> {
	const CANDIDATES: [&str; 5] = [
		"/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/noto-cjk/NotoSansCJKjp-Regular.otf",
		"/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
		"/usr/share/fonts/OTF/NotoSansCJK-Regular.ttc",
	];
	for path in CANDIDATES {
		if PathBuf::from(path).is_file() {
			return Some(PathBuf::from(path));
		}
	}
	for root in ["/usr/share/fonts", "/usr/local/share/fonts"] {
		let root = PathBuf::from(root);
		if !root.is_dir() {
			continue;
		}
		let mut stack = vec![root];
		while let Some(dir) = stack.pop() {
			if let Ok(entries) = std::fs::read_dir(&dir) {
				for entry in entries.flatten() {
					let p = entry.path();
					if p.is_dir() {
						stack.push(p);
					} else if p
						.extension()
						.is_some_and(|e| e == "ttc" || e == "otf" || e == "ttf")
						&& p.to_string_lossy().contains("CJK")
					{
						return Some(p);
					}
				}
			}
		}
	}
	None
}
