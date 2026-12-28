use eco_music::search::SearchRegex;

#[test]
fn supports_pcre2_lookaround_shorthands_and_backreferences() {
	assert!(SearchRegex::is_pcre2_available(), "PCRE2 backend available");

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
