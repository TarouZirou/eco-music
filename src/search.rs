//! PCRE2（Perl Compatible Regular Expressions）正規表現検索エンジン。
//!
//! Linux 標準の `libpcre2-8.so.0` を `dlopen` で動的ロードするため、追加クレート依存ゼロ・
//! バイナリ肥大ゼロでフル PCRE2 構文（`\d` `\w` `\b` `(?:...)` `(?=...)` `(?!...)` `(?i)`
//! 非貪欲 `*?` 後方参照 `\1` Unicode 特性 `\p{Han}` `\p{Hiragana}` 等）を高速実行する。
//! `libpcre2-8.so.0` 非搭載環境では glibc POSIX ERE へ自動フォールバックする。

use std::ffi::{CStr, CString, c_int, c_void};
use std::mem::MaybeUninit;
use std::sync::{Once, OnceLock};

const PCRE2_CASELESS: u32 = 0x0000_0008;
const PCRE2_UCP: u32 = 0x0002_0000;
const PCRE2_UTF: u32 = 0x0008_0000;

type FnPcre2Compile8 = unsafe extern "C" fn(
	*const u8,
	usize,
	u32,
	*mut c_int,
	*mut usize,
	*mut c_void,
) -> *mut c_void;
type FnPcre2MatchDataCreate =
	unsafe extern "C" fn(*const c_void, *mut c_void) -> *mut c_void;
type FnPcre2Match8 = unsafe extern "C" fn(
	*const c_void,
	*const u8,
	usize,
	usize,
	u32,
	*mut c_void,
	*mut c_void,
) -> c_int;
type FnPcre2MatchDataFree = unsafe extern "C" fn(*mut c_void);
type FnPcre2CodeFree = unsafe extern "C" fn(*mut c_void);
type FnPcre2GetErrorMessage = unsafe extern "C" fn(c_int, *mut u8, usize) -> c_int;

struct Pcre2Lib {
	compile: FnPcre2Compile8,
	match_data_create: FnPcre2MatchDataCreate,
	match_exec: FnPcre2Match8,
	match_data_free: FnPcre2MatchDataFree,
	code_free: FnPcre2CodeFree,
	get_error_message: FnPcre2GetErrorMessage,
}

unsafe impl Send for Pcre2Lib {}
unsafe impl Sync for Pcre2Lib {}

fn load_pcre2() -> Option<&'static Pcre2Lib> {
	static LIB: OnceLock<Option<Pcre2Lib>> = OnceLock::new();
	LIB.get_or_init(|| {
		let h = unsafe {
			libc::dlopen(
				c"libpcre2-8.so.0".as_ptr(),
				libc::RTLD_LAZY | libc::RTLD_LOCAL,
			)
		};
		if h.is_null() {
			return None;
		}
		macro_rules! sym {
			($name:literal, $ty:ty) => {{
				let p = unsafe { libc::dlsym(h, $name.as_ptr()) };
				if p.is_null() {
					unsafe { libc::dlclose(h) };
					return None;
				}
				unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
			}};
		}
		Some(Pcre2Lib {
			compile: sym!(c"pcre2_compile_8", FnPcre2Compile8),
			match_data_create: sym!(
				c"pcre2_match_data_create_from_pattern_8",
				FnPcre2MatchDataCreate
			),
			match_exec: sym!(c"pcre2_match_8", FnPcre2Match8),
			match_data_free: sym!(c"pcre2_match_data_free_8", FnPcre2MatchDataFree),
			code_free: sym!(c"pcre2_code_free_8", FnPcre2CodeFree),
			get_error_message: sym!(c"pcre2_get_error_message_8", FnPcre2GetErrorMessage),
		})
	})
	.as_ref()
}

fn ensure_utf8_ctype() {
	static INIT: Once = Once::new();
	INIT.call_once(|| unsafe {
		let cur = libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
		let needs_fallback = cur.is_null()
			|| CStr::from_ptr(cur)
				.to_str()
				.is_ok_and(|s| s == "C" || s == "POSIX");
		if needs_fallback {
			let r = libc::setlocale(libc::LC_CTYPE, c"C.UTF-8".as_ptr());
			if r.is_null() {
				libc::setlocale(libc::LC_CTYPE, c"en_US.UTF-8".as_ptr());
			}
		}
	});
}

enum CompiledInner {
	Pcre2 {
		lib: &'static Pcre2Lib,
		code: *mut c_void,
		match_data: *mut c_void,
	},
	PosixEre(libc::regex_t),
}

/// コンパイル済み PCRE2 正規表現（`libpcre2-8.so.0` 非搭載環境では POSIX ERE へフォールバック）。
pub struct SearchRegex {
	inner: CompiledInner,
}

unsafe impl Send for SearchRegex {}

impl SearchRegex {
	/// PCRE2 パターンをコンパイルする。構文エラー時はエラー詳細文字列を返す。
	pub fn compile(pattern: &str, case_sensitive: bool) -> Result<Self, String> {
		if let Some(lib) = load_pcre2() {
			return Self::compile_pcre2(lib, pattern, case_sensitive);
		}
		Self::compile_posix_ere(pattern, case_sensitive)
	}

	/// `libpcre2-8.so.0` が利用可能か（テスト確認用）。
	pub fn is_pcre2_available() -> bool {
		load_pcre2().is_some()
	}

	fn compile_pcre2(
		lib: &'static Pcre2Lib,
		pattern: &str,
		case_sensitive: bool,
	) -> Result<Self, String> {
		let mut options = PCRE2_UTF | PCRE2_UCP;
		if !case_sensitive {
			options |= PCRE2_CASELESS;
		}
		let mut err_code: c_int = 0;
		let mut err_offset: usize = 0;
		let code = unsafe {
			(lib.compile)(
				pattern.as_ptr(),
				pattern.len(),
				options,
				&mut err_code,
				&mut err_offset,
				std::ptr::null_mut(),
			)
		};
		if code.is_null() {
			let mut buf = [0u8; 256];
			let n = unsafe { (lib.get_error_message)(err_code, buf.as_mut_ptr(), buf.len()) };
			let msg = if n > 0 {
				String::from_utf8_lossy(&buf[..(n as usize).min(buf.len())]).into_owned()
			} else {
				"Invalid PCRE pattern".to_owned()
			};
			return Err(format!("{msg} (at offset {err_offset})"));
		}
		let match_data = unsafe { (lib.match_data_create)(code, std::ptr::null_mut()) };
		if match_data.is_null() {
			unsafe {
				(lib.code_free)(code);
			}
			return Err("Failed to allocate PCRE2 match data".to_owned());
		}
		Ok(Self {
			inner: CompiledInner::Pcre2 {
				lib,
				code,
				match_data,
			},
		})
	}

	fn compile_posix_ere(pattern: &str, case_sensitive: bool) -> Result<Self, String> {
		ensure_utf8_ctype();
		let c_pat = CString::new(pattern).map_err(|_| "Pattern contains NUL byte".to_owned())?;
		let mut flags = libc::REG_EXTENDED | libc::REG_NOSUB;
		if !case_sensitive {
			flags |= libc::REG_ICASE;
		}
		let mut preg = MaybeUninit::<libc::regex_t>::uninit();
		let rc = unsafe { libc::regcomp(preg.as_mut_ptr(), c_pat.as_ptr(), flags) };
		if rc != 0 {
			let mut err_buf = [0u8; 256];
			unsafe {
				libc::regerror(
					rc,
					preg.as_ptr(),
					err_buf.as_mut_ptr().cast::<libc::c_char>(),
					err_buf.len(),
				);
			}
			let msg = CStr::from_bytes_until_nul(&err_buf)
				.ok()
				.and_then(|s| s.to_str().ok())
				.unwrap_or("Invalid regular expression")
				.to_owned();
			return Err(msg);
		}
		Ok(Self {
			inner: CompiledInner::PosixEre(unsafe { preg.assume_init() }),
		})
	}

	/// 対象文字列が正規表現に一致するか判定する。
	pub fn is_match(&self, text: &str) -> bool {
		match &self.inner {
			CompiledInner::Pcre2 {
				lib,
				code,
				match_data,
			} => {
				let rc = unsafe {
					(lib.match_exec)(
						*code,
						text.as_ptr(),
						text.len(),
						0,
						0,
						*match_data,
						std::ptr::null_mut(),
					)
				};
				rc >= 0
			}
			CompiledInner::PosixEre(preg) => {
				let c_text = match CString::new(text) {
					Ok(c) => c,
					Err(_) => {
						let cleaned: String = text.chars().filter(|&ch| ch != '\0').collect();
						match CString::new(cleaned) {
							Ok(c) => c,
							Err(_) => return false,
						}
					}
				};
				let rc = unsafe {
					libc::regexec(preg, c_text.as_ptr(), 0, std::ptr::null_mut(), 0)
				};
				rc == 0
			}
		}
	}
}

impl Drop for SearchRegex {
	fn drop(&mut self) {
		match &mut self.inner {
			CompiledInner::Pcre2 {
				lib,
				code,
				match_data,
			} => unsafe {
				(lib.match_data_free)(*match_data);
				(lib.code_free)(*code);
			},
			CompiledInner::PosixEre(preg) => unsafe {
				libc::regfree(preg);
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn supports_pcre2_lookaround_shorthands_and_backreferences() {
		assert!(SearchRegex::is_pcre2_available(), "libpcre2-8.so.0 present on Arch");

		// 否定先読み `(?!...)` + 単語境界 `\b`
		let no_live = SearchRegex::compile(r"^(?!.*\blive\b).*\bOrgans?\b", false).unwrap();
		assert!(no_live.is_match("Steve Reich - Four Organs"));
		assert!(!no_live.is_match("Steve Reich - Four Organs (Live 1973)"));

		// 非キャプチャグループ `(?:...)` + `\d{4}` + 非貪欲 `.*?`
		let remaster = SearchRegex::compile(r"(?:Remaster(?:ed)?).*?\d{4}", false).unwrap();
		assert!(remaster.is_match("Echoes - Remastered 2023"));
		assert!(!remaster.is_match("Echoes (Original)"));

		// 後方参照 `\1`
		let dup = SearchRegex::compile(r"\b(\w+)\s+\1\b", false).unwrap();
		assert!(dup.is_match("Bye Bye Blackbird"));
		assert!(!dup.is_match("Blackbird"));
	}

	#[test]
	fn respects_case_sensitivity_and_inline_flag() {
		let ci = SearchRegex::compile("nimrodel", false).unwrap();
		assert!(ci.is_match("Nimrodel (Medley)"));

		let cs = SearchRegex::compile("nimrodel", true).unwrap();
		assert!(!cs.is_match("Nimrodel (Medley)"));
		assert!(cs.is_match("nimrodel"));

		let inline = SearchRegex::compile("(?i)nimrodel", true).unwrap();
		assert!(inline.is_match("Nimrodel (Medley)"));
	}

	#[test]
	fn matches_utf8_and_unicode_properties() {
		let jp = SearchRegex::compile(r"\p{Hiragana}+|丸の内", false).unwrap();
		assert!(jp.is_match("夜に駆ける / YOASOBI"));
		assert!(jp.is_match("丸の内サディスティック"));
		assert!(!jp.is_match("Starless"));

		let multi = SearchRegex::compile(r"\p{Cyrillic}+|\p{Hangul}+|简体", false).unwrap();
		assert!(multi.is_match("Привет Мир"));
		assert!(multi.is_match("한국어 테스트"));
		assert!(multi.is_match("简体中文"));
	}

	#[test]
	fn reports_syntax_error_on_invalid_pcre() {
		assert!(SearchRegex::compile("[unclosed", false).is_err());
		assert!(SearchRegex::compile("(unclosed", false).is_err());
		assert!(SearchRegex::compile("*invalid", false).is_err());
	}
}
