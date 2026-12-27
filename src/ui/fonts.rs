//! システムフォントを読み取り専用でメモリマップし、CJK フォントもヒープへ複製しない。
//! Unix では新規グリフ描画後に MADV_DONTNEED で不要なページを解放する。

use memmap2::Mmap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// egui が保持するフォントデータはプロセスの終了まで有効。複数の Context でも共有する。
static FONTS: LazyLock<Vec<(&'static str, Mmap)>> = LazyLock::new(|| {
	system_fonts()
		.into_iter()
		.filter_map(|(name, path)| Some((name, map_font(&path?)?)))
		.collect()
});

#[derive(Default)]
pub struct FontStore {
	mappings: &'static [(&'static str, Mmap)],
}

impl FontStore {
	pub fn install(ctx: &egui::Context) -> Self {
		let store = Self { mappings: &FONTS };
		let mut fonts = egui::FontDefinitions::empty();
		let mut order = Vec::new();
		for &(name, ref bytes) in store.mappings {
			fonts
				.font_data
				.insert(name.into(), egui::FontData::from_static(bytes).into());
			order.push(name.to_owned());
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

	pub fn release_pages(&self) {
		#[cfg(unix)]
		for (_, data) in self.mappings {
			// 読み取り専用のファイルマッピングのため、必要なページは再読み込みできる。
			unsafe {
				libc::madvise(
					data.as_ptr().cast_mut().cast(),
					data.len(),
					libc::MADV_DONTNEED,
				);
			}
		}
	}
}

fn map_font(path: &Path) -> Option<Mmap> {
	let file = std::fs::File::open(path).ok()?;
	let len = file.metadata().ok()?.len();
	if len == 0 || len > 128 * 1024 * 1024 {
		return None;
	}
	// Safety: OS 管理下のシステムフォントのみを対象とし、使用中の内容は不変とする。
	let data = unsafe { Mmap::map(&file).ok()? };
	#[cfg(unix)]
	let _ = data.advise(memmap2::Advice::Random);
	Some(data)
}

#[cfg(any(target_os = "macos", windows))]
fn first_font(root: &Path, names: &[&str]) -> Option<PathBuf> {
	names
		.iter()
		.map(|name| root.join(name))
		.find(|p| p.is_file())
}

#[cfg(target_os = "macos")]
fn system_fonts() -> [(&'static str, Option<PathBuf>); 4] {
	let root = Path::new("/System/Library/Fonts");
	[
		(
			"eco-latin",
			first_font(root, &["Supplemental/Arial.ttf", "Helvetica.ttc"]),
		),
		("eco-symbols", first_font(root, &["Apple Symbols.ttf"])),
		(
			"eco-ja",
			first_font(root, &["ヒラギノ角ゴシック W3.ttc", "Hiragino Sans W3.ttc"]),
		),
		(
			"eco-cjk",
			first_font(root, &["Supplemental/Arial Unicode.ttf", "PingFang.ttc"]),
		),
	]
}

#[cfg(windows)]
fn system_fonts() -> [(&'static str, Option<PathBuf>); 6] {
	let root =
		PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
			.join("Fonts");
	// 日本語フォントが未導入でも、他の言語パックで提供される文字を利用する。
	[
		(
			"eco-latin",
			first_font(&root, &["segoeui.ttf", "arial.ttf"]),
		),
		("eco-symbols", first_font(&root, &["seguisym.ttf"])),
		(
			"eco-ja",
			first_font(&root, &["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]),
		),
		(
			"eco-zh-hans",
			first_font(&root, &["msyh.ttc", "simsun.ttc"]),
		),
		(
			"eco-zh-hant",
			first_font(&root, &["msjh.ttc", "mingliu.ttc"]),
		),
		("eco-ko", first_font(&root, &["malgun.ttf", "gulim.ttc"])),
	]
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_fonts() -> [(&'static str, Option<PathBuf>); 2] {
	[
		("eco-latin", find_latin_font()),
		("eco-cjk", find_cjk_font()),
	]
}

#[cfg(not(any(target_os = "macos", windows)))]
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

#[cfg(not(any(target_os = "macos", windows)))]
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

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn desktop_fonts_remain_readable_after_reclaim() {
	let store = FontStore::install(&egui::Context::default());
	store.release_pages();
	assert!(store.mappings.iter().any(|(name, _)| *name == "eco-latin"));
	#[cfg(target_os = "macos")]
	assert!(store.mappings.iter().any(|(name, _)| *name == "eco-ja"));
	for (name, bytes) in store.mappings {
		assert!(
			bytes.starts_with(b"ttcf")
				|| bytes.starts_with(b"\x00\x01\x00\x00")
				|| bytes.starts_with(b"OTTO"),
			"{name}"
		);
	}
}
