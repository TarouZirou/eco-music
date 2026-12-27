//! macOS と Windows では、システムに PCRE2 がなくてもビルドできるバインディングを使う。

use pcre2::bytes::{Regex, RegexBuilder};

pub struct SearchRegex(Regex);

impl SearchRegex {
	pub fn compile(pattern: &str, case_sensitive: bool) -> Result<Self, String> {
		RegexBuilder::new()
			.utf(true)
			.ucp(true)
			.caseless(!case_sensitive)
			.build(pattern)
			.map(Self)
			.map_err(|err| err.to_string())
	}

	pub fn is_pcre2_available() -> bool {
		true
	}

	pub fn is_match(&self, text: &str) -> bool {
		self.0.is_match(text.as_bytes()).unwrap_or(false)
	}
}
