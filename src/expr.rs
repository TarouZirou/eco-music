//! 音楽リンク・再生リスト・ローカルパスの集合論理演算パーサおよび評価器。
//!
//! 対応演算子（優先順位 高→低）:
//! - `( ... )` : グループ化
//! - `&` / `&&` / `∩` : 共通部分（AND / Intersection）
//! - `-` / `\` : 差集合（Difference, 左にのみ含まれる曲）
//! - `^` : 対称差（XOR, どちらか片方にのみ含まれる曲）
//! - `|` / `||` / `∪` : 和集合（OR / Union）
//!
//! URL クエリ内の `&`（例: `?v=abc&list=PL123`）やパス内の `-`（例: `my-music`）は
//! 空白や括弧に隣接していない限りアトムの一部として保持するため、既存 URL と完全互換。

use crate::extract::{Track, TrackSource};
use crate::urls::{self, InputKind, UrlError};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetExpr {
	Atom { raw: String, kind: InputKind },
	Union(Box<SetExpr>, Box<SetExpr>),
	Intersect(Box<SetExpr>, Box<SetExpr>),
	Diff(Box<SetExpr>, Box<SetExpr>),
	Xor(Box<SetExpr>, Box<SetExpr>),
}

impl SetExpr {
	/// 論理演算子を含む複合式かどうか。
	pub fn is_compound(&self) -> bool {
		!matches!(self, Self::Atom { .. })
	}

	/// 単曲入力として自動再生すべきか（単一アトムかつ単曲のみ）。
	pub fn is_single_track(&self) -> bool {
		matches!(self, Self::Atom { kind, .. } if kind.is_single_track())
	}

	/// ブックマーク保存・表示用の正規化文字列表現。
	/// 複合式内の空白・記号付きローカルパスは再パース可能なよう引用符で保護する。
	pub fn canonical(&self) -> String {
		match self {
			Self::Atom { kind, .. } => kind.canonical(),
			Self::Union(l, r) => format!("({}) | ({})", l.canonical_nested(), r.canonical_nested()),
			Self::Intersect(l, r) => {
				format!("({}) & ({})", l.canonical_nested(), r.canonical_nested())
			}
			Self::Diff(l, r) => format!("({}) - ({})", l.canonical_nested(), r.canonical_nested()),
			Self::Xor(l, r) => format!("({}) ^ ({})", l.canonical_nested(), r.canonical_nested()),
		}
	}

	fn canonical_nested(&self) -> String {
		match self {
			Self::Atom {
				kind: InputKind::LocalPath(p),
				..
			} => {
				let s = p.to_string_lossy();
				let needs_quote = s.chars().any(|c| {
					c.is_whitespace()
						|| matches!(c, '(' | ')' | '|' | '&' | '^' | '\\' | '∪' | '∩')
				});
				if !needs_quote {
					s.into_owned()
				} else if !s.contains('"') {
					format!("\"{s}\"")
				} else if !s.contains('\'') {
					format!("'{s}'")
				} else if let Ok(uri) = url::Url::from_file_path(p) {
					uri.to_string()
				} else {
					s.into_owned()
				}
			}
			_ => self.canonical(),
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
	LParen,
	RParen,
	Union,
	Intersect,
	Diff,
	Xor,
	Atom(String),
}

/// 入力文字列を集合演算式としてパースし、各アトムを `urls::classify_input` で検証する。
pub fn parse_expr(input: &str) -> Result<SetExpr, UrlError> {
	let trimmed = input.trim();
	if trimmed.is_empty() {
		return Err(UrlError("URL または論理式を入力してください".into()));
	}
	// 実在する単一のローカルファイル・フォルダパス（` - `, ` & `, `\`, `(`, `)`, `|` 等を含み得る）は
	// 集合演算子として分割せず、classify_input で対応音声拡張子・ディレクトリ検証を行って返す。
	if urls::parse_local_path(trimmed).is_some() {
		let kind = urls::classify_input(trimmed)?;
		return Ok(SetExpr::Atom {
			raw: trimmed.to_owned(),
			kind,
		});
	}
	// 単一の有効 URL としてそのまま解釈可能かつ括弧・演算子を含まない場合は高速経路
	if !trimmed.starts_with('(')
		&& !contains_unquoted_operator(trimmed)
		&& let Ok(kind) = urls::classify_input(trimmed)
	{
		return Ok(SetExpr::Atom {
			raw: trimmed.to_owned(),
			kind,
		});
	}

	let tokens = tokenize(trimmed)?;
	if tokens.is_empty() {
		return Err(UrlError("URL または論理式を入力してください".into()));
	}
	let mut pos = 0usize;
	let expr = parse_union(&tokens, &mut pos)?;
	if pos != tokens.len() {
		return Err(UrlError("論理式の括弧または演算子が不正です".into()));
	}
	Ok(expr)
}

/// 文字列に集合演算子らしき記号が含まれているか軽く判定する。
fn contains_unquoted_operator(s: &str) -> bool {
	if s.contains('|') || s.contains('∪') || s.contains('∩') || s.contains('^') || s.contains('\\')
	{
		return true;
	}
	if s.contains("&&") || s.contains(" & ") || s.contains(" - ") || s.contains(")&")
		|| s.contains("&(")
	{
		return true;
	}
	false
}

const MAX_PAREN_DEPTH: usize = 32;

fn tokenize(input: &str) -> Result<Vec<Token>, UrlError> {
	let chars: Vec<char> = input.chars().collect();
	let len = chars.len();
	let mut i = 0usize;
	let mut tokens = Vec::new();
	let mut paren_depth = 0usize;

	while i < len {
		if chars[i].is_whitespace() {
			i += 1;
			continue;
		}
		let c = chars[i];
		if c == '(' {
			paren_depth += 1;
			if paren_depth > MAX_PAREN_DEPTH {
				return Err(UrlError("括弧のネストが深すぎます".into()));
			}
			tokens.push(Token::LParen);
			i += 1;
			continue;
		}
		if c == ')' {
			if paren_depth == 0 {
				return Err(UrlError("閉じ括弧 ')' が余分です".into()));
			}
			paren_depth -= 1;
			tokens.push(Token::RParen);
			i += 1;
			continue;
		}
		if c == '|' {
			if i + 1 < len && chars[i + 1] == '|' {
				i += 2;
			} else {
				i += 1;
			}
			tokens.push(Token::Union);
			continue;
		}
		if c == '∪' {
			tokens.push(Token::Union);
			i += 1;
			continue;
		}
		if c == '∩' {
			tokens.push(Token::Intersect);
			i += 1;
			continue;
		}
		if c == '&' {
			if i + 1 < len && chars[i + 1] == '&' {
				i += 2;
			} else {
				i += 1;
			}
			tokens.push(Token::Intersect);
			continue;
		}
		if c == '^' {
			tokens.push(Token::Xor);
			i += 1;
			continue;
		}
		if c == '\\' {
			tokens.push(Token::Diff);
			i += 1;
			continue;
		}
		if c == '-'
			&& matches!(tokens.last(), Some(Token::Atom(_) | Token::RParen))
			&& (i + 1 >= len || chars[i + 1].is_whitespace() || chars[i + 1] == '(')
		{
			tokens.push(Token::Diff);
			i += 1;
			continue;
		}

		// クォート付きアトム（空白を含むローカルパス向け）
		if c == '"' || c == '\'' {
			let quote = c;
			i += 1;
			let start = i;
			while i < len && chars[i] != quote {
				i += 1;
			}
			if i >= len {
				return Err(UrlError("引用符が閉じていません".into()));
			}
			let atom: String = chars[start..i].iter().collect();
			i += 1;
			tokens.push(Token::Atom(atom));
			continue;
		}

		// 通常アトム（URL またはローカルパス）
		// URL 内の `&` や `-` は、前後に空白や括弧境界がない限りそのままアトムへ取り込む。
		let mut atom = String::new();
		while i < len {
			let ch = chars[i];
			if ch.is_whitespace() {
				break;
			}
			if ch == ')' && paren_depth > 0 {
				break;
			}
			if matches!(ch, '|' | '∪' | '∩' | '^' | '\\') {
				break;
			}
			if ch == '&' {
				// `&&` または直後に `(` がある場合は演算子境界
				if i + 1 < len && (chars[i + 1] == '&' || chars[i + 1] == '(') {
					break;
				}
			}
			atom.push(ch);
			i += 1;
		}
		if !atom.is_empty() {
			tokens.push(Token::Atom(atom));
		}
	}

	if paren_depth != 0 {
		return Err(UrlError("開き括弧 '(' が閉じていません".into()));
	}
	Ok(tokens)
}

fn parse_union(tokens: &[Token], pos: &mut usize) -> Result<SetExpr, UrlError> {
	let mut left = parse_xor(tokens, pos)?;
	while matches!(tokens.get(*pos), Some(Token::Union)) {
		*pos += 1;
		let right = parse_xor(tokens, pos)?;
		left = SetExpr::Union(Box::new(left), Box::new(right));
	}
	Ok(left)
}

fn parse_xor(tokens: &[Token], pos: &mut usize) -> Result<SetExpr, UrlError> {
	let mut left = parse_diff(tokens, pos)?;
	while matches!(tokens.get(*pos), Some(Token::Xor)) {
		*pos += 1;
		let right = parse_diff(tokens, pos)?;
		left = SetExpr::Xor(Box::new(left), Box::new(right));
	}
	Ok(left)
}

fn parse_diff(tokens: &[Token], pos: &mut usize) -> Result<SetExpr, UrlError> {
	let mut left = parse_intersect(tokens, pos)?;
	while matches!(tokens.get(*pos), Some(Token::Diff)) {
		*pos += 1;
		let right = parse_intersect(tokens, pos)?;
		left = SetExpr::Diff(Box::new(left), Box::new(right));
	}
	Ok(left)
}

fn parse_intersect(tokens: &[Token], pos: &mut usize) -> Result<SetExpr, UrlError> {
	let mut left = parse_primary(tokens, pos)?;
	while matches!(tokens.get(*pos), Some(Token::Intersect)) {
		*pos += 1;
		let right = parse_primary(tokens, pos)?;
		left = SetExpr::Intersect(Box::new(left), Box::new(right));
	}
	Ok(left)
}

fn parse_primary(tokens: &[Token], pos: &mut usize) -> Result<SetExpr, UrlError> {
	match tokens.get(*pos) {
		Some(Token::LParen) => {
			*pos += 1;
			let inner = parse_union(tokens, pos)?;
			if !matches!(tokens.get(*pos), Some(Token::RParen)) {
				return Err(UrlError("対応する閉じ括弧 ')' がありません".into()));
			}
			*pos += 1;
			Ok(inner)
		}
		Some(Token::Atom(raw)) => {
			*pos += 1;
			let kind = urls::classify_input(raw)?;
			Ok(SetExpr::Atom {
				raw: raw.clone(),
				kind,
			})
		}
		_ => Err(UrlError("演算子の前後に有効なリンクを指定してください".into())),
	}
}

/// 曲の同一性判定用シグネチャ群（YouTube ID・完全キー・正規化タイトル＋アーティスト）。
/// 異なる配信サイト間（例: YouTube 再生リスト & Spotify 再生リスト）でも同じ曲を一致させる。
fn track_fingerprints(track: &Track) -> Vec<String> {
	let mut keys = Vec::with_capacity(4);
	keys.push(format!("k:{}", track.key()));

	let norm_display = normalize_text(&track.title);
	if !norm_display.is_empty() {
		keys.push(format!("t:{norm_display}"));
	}

	if let Some((a, b)) = split_artist_title(&track.title) {
		let na = normalize_text(a);
		let nb = normalize_text(b);
		if !na.is_empty() && !nb.is_empty() {
			keys.push(format!("p:{na}|{nb}"));
			keys.push(format!("p:{nb}|{na}"));
		}
	}

	if let TrackSource::SearchQuery { artist, title, .. } = &track.source {
		let na = normalize_text(artist);
		let nt = normalize_text(title);
		if !na.is_empty() && !nt.is_empty() {
			keys.push(format!("p:{na}|{nt}"));
			keys.push(format!("p:{nt}|{na}"));
			keys.push(format!("t:{na} {nt}"));
		}
	}

	keys
}

fn split_artist_title(raw: &str) -> Option<(&str, &str)> {
	for sep in [" - ", " – ", " — ", " / "] {
		if let Some((l, r)) = raw.split_once(sep) {
			return Some((l.trim(), r.trim()));
		}
	}
	None
}

/// タイトル比較用の正規化（装飾括弧・Official Video/Audio・記号・余剰空白を除去）。
pub fn normalize_text(raw: &str) -> String {
	let lower = raw.to_lowercase();
	let mut stripped = String::with_capacity(lower.len());
	let mut depth = 0usize;
	let mut paren_buf = String::new();

	for ch in lower.chars() {
		if ch == '(' || ch == '[' || ch == '【' || ch == '（' {
			if depth == 0 {
				paren_buf.clear();
			} else {
				paren_buf.push(ch);
			}
			depth += 1;
		} else if ch == ')' || ch == ']' || ch == '】' || ch == '）' {
			if depth > 0 {
				depth -= 1;
				if depth == 0 {
					if !is_noise_tag(&paren_buf) {
						stripped.push(' ');
						stripped.push_str(&paren_buf);
						stripped.push(' ');
					}
					paren_buf.clear();
				} else {
					paren_buf.push(ch);
				}
			}
		} else if depth > 0 {
			paren_buf.push(ch);
		} else {
			stripped.push(ch);
		}
	}
	if !paren_buf.is_empty() {
		stripped.push(' ');
		stripped.push_str(&paren_buf);
	}

	let mut out = String::with_capacity(stripped.len());
	let mut prev_space = true;
	for ch in stripped.chars() {
		if ch.is_alphanumeric() {
			out.push(ch);
			prev_space = false;
		} else if !prev_space {
			out.push(' ');
			prev_space = true;
		}
	}
	out.trim().to_owned()
}

fn is_noise_tag(tag: &str) -> bool {
	let t = tag.trim();
	t.contains("official")
		|| t.contains("audio")
		|| t.contains("video")
		|| t.contains("lyric")
		|| t.contains("remaster")
		|| t.contains("topic")
		|| matches!(t, "mv" | "pv" | "hd" | "hq" | "4k" | "full" | "explicit")
}

/// 2 つの曲リストの和集合（重複除去・順序保持）。
pub fn eval_union(left: Vec<Track>, right: Vec<Track>) -> Vec<Track> {
	let mut seen = HashSet::new();
	let mut out = Vec::with_capacity(left.len() + right.len());
	for t in left.into_iter().chain(right) {
		let fps = track_fingerprints(&t);
		if fps.iter().any(|k| seen.contains(k)) {
			continue;
		}
		for k in fps {
			seen.insert(k);
		}
		out.push(t);
	}
	out
}

/// 2 つの曲リストの共通部分（左の順序を保持・重複除去）。
pub fn eval_intersect(left: Vec<Track>, right: Vec<Track>) -> Vec<Track> {
	let mut right_keys = HashSet::new();
	for t in &right {
		for k in track_fingerprints(t) {
			right_keys.insert(k);
		}
	}
	let mut emitted = HashSet::new();
	let mut out = Vec::new();
	for t in left {
		let fps = track_fingerprints(&t);
		if fps.iter().any(|k| right_keys.contains(k)) && !fps.iter().any(|k| emitted.contains(k)) {
			for k in fps {
				emitted.insert(k);
			}
			out.push(t);
		}
	}
	out
}

/// 2 つの曲リストの差集合（左にあって右にない曲）。
pub fn eval_diff(left: Vec<Track>, right: Vec<Track>) -> Vec<Track> {
	let mut right_keys = HashSet::new();
	for t in &right {
		for k in track_fingerprints(t) {
			right_keys.insert(k);
		}
	}
	let mut emitted = HashSet::new();
	let mut out = Vec::new();
	for t in left {
		let fps = track_fingerprints(&t);
		if !fps.iter().any(|k| right_keys.contains(k)) && !fps.iter().any(|k| emitted.contains(k)) {
			for k in fps {
				emitted.insert(k);
			}
			out.push(t);
		}
	}
	out
}

/// 2 つの曲リストの対称差（どちらか一方にのみ含まれる曲）。
pub fn eval_xor(left: Vec<Track>, right: Vec<Track>) -> Vec<Track> {
	let mut left_keys = HashSet::new();
	for t in &left {
		for k in track_fingerprints(t) {
			left_keys.insert(k);
		}
	}
	let mut right_keys = HashSet::new();
	for t in &right {
		for k in track_fingerprints(t) {
			right_keys.insert(k);
		}
	}
	let mut emitted = HashSet::new();
	let mut out = Vec::new();
	for t in left {
		let fps = track_fingerprints(&t);
		if !fps.iter().any(|k| right_keys.contains(k)) && !fps.iter().any(|k| emitted.contains(k)) {
			for k in fps {
				emitted.insert(k);
			}
			out.push(t);
		}
	}
	for t in right {
		let fps = track_fingerprints(&t);
		if !fps.iter().any(|k| left_keys.contains(k)) && !fps.iter().any(|k| emitted.contains(k)) {
			for k in fps {
				emitted.insert(k);
			}
			out.push(t);
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_union_and_intersect_with_parens_and_query_ampersand() {
		let e1 = parse_expr(
			"(https://www.youtube.com/playlist?list=PLaaa) | (https://www.youtube.com/playlist?list=PLbbb)",
		)
		.unwrap();
		assert!(matches!(e1, SetExpr::Union(_, _)));
		assert!(e1.is_compound());

		let e2 = parse_expr(
			"(https://www.youtube.com/watch?v=abcdefghijk&list=PLaaa)&(https://www.youtube.com/watch?v=12345678901&list=PLbbb)",
		)
		.unwrap();
		assert!(matches!(e2, SetExpr::Intersect(_, _)));

		// 単一 URL 内の `&` は分割されない
		let single = parse_expr("https://www.youtube.com/watch?v=abcdefghijk&list=PLaaa").unwrap();
		assert!(!single.is_compound());
		assert_eq!(
			single.canonical(),
			"https://www.youtube.com/playlist?list=PLaaa"
		);
	}

	#[test]
	fn respects_operator_precedence_and_nesting() {
		// A | B & C == A | (B & C)
		let e = parse_expr(
			"https://youtu.be/aaaaaaaaaaa | https://youtu.be/bbbbbbbbbbb & https://youtu.be/ccccccccccc",
		)
		.unwrap();
		assert!(matches!(e, SetExpr::Union(_, r) if matches!(*r, SetExpr::Intersect(_, _))));

		// ((A | B) & C) - D
		let nested = parse_expr(
			"((https://youtu.be/aaaaaaaaaaa | https://youtu.be/bbbbbbbbbbb) & https://youtu.be/ccccccccccc) - (https://youtu.be/ddddddddddd)",
		)
		.unwrap();
		assert!(matches!(nested, SetExpr::Diff(_, _)));
	}

	#[test]
	fn parses_local_paths_containing_operator_and_paren_characters() {
		let dir = std::env::temp_dir().join(format!("eco-music-expr-{}", std::process::id()));
		let _ = std::fs::create_dir_all(&dir);
		let names = [
			"Artist - Song (Live).wav",
			"Simon & Garfunkel - Bridge.flac",
			"Track A | Track B.mp3",
		];
		for name in names {
			let p = dir.join(name);
			std::fs::write(&p, b"RIFF").unwrap();
			let parsed = parse_expr(&p.to_string_lossy()).unwrap_or_else(|e| {
				panic!("failed to parse existing local file {name:?}: {e}");
			});
			assert!(!parsed.is_compound(), "{name:?} must parse as single local Atom");
		}
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn rejects_non_audio_local_files_and_deep_nesting_and_roundtrips_spaced_compound_bookmarks() {
		let dir = std::env::temp_dir().join(format!("eco-music-sbtm-expr-{}", std::process::id()));
		let _ = std::fs::create_dir_all(&dir);

		// BUG-E1: non-audio local files must be rejected by parse_expr just like classify_input
		let txt = dir.join("notes.txt");
		std::fs::write(&txt, b"hello").unwrap();
		assert!(
			parse_expr(&txt.to_string_lossy()).is_err(),
			"non-audio .txt file must be rejected"
		);

		// BUG-E2: compound expression with spaced local folders must round-trip via canonical()
		let d1 = dir.join("My Rock Music");
		let d2 = dir.join("Jazz & Blues (Live)");
		std::fs::create_dir_all(&d1).unwrap();
		std::fs::create_dir_all(&d2).unwrap();
		let raw = format!("\"{}\" | \"{}\"", d1.display(), d2.display());
		let parsed = parse_expr(&raw).unwrap();
		let canon = parsed.canonical();
		let reparsed = parse_expr(&canon).unwrap_or_else(|e| {
			panic!("canonical compound expr failed to re-parse: {canon:?} -> {e}");
		});
		assert_eq!(reparsed.canonical(), canon);

		// BUG-E3: excessive parenthesis nesting must return Err instead of risking stack overflow
		let deep = format!(
			"{}https://youtu.be/abcdefghijk{}",
			"(".repeat(64),
			")".repeat(64)
		);
		assert!(parse_expr(&deep).is_err(), "excessive paren nesting must be rejected");

		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn rejects_malformed_expressions() {
		assert!(parse_expr("(https://youtu.be/aaaaaaaaaaa").is_err());
		assert!(parse_expr("https://youtu.be/aaaaaaaaaaa)").is_err());
		assert!(parse_expr("https://youtu.be/aaaaaaaaaaa |").is_err());
		assert!(parse_expr("| https://youtu.be/aaaaaaaaaaa").is_err());
		assert!(parse_expr("()").is_err());
	}

	#[test]
	fn set_operations_match_by_id_and_cross_platform_title() {
		let yt_a = Track::new("aaaaaaaaaaa", "Steve Reich - Four Organs (Official Audio)").unwrap();
		let yt_b = Track::new("bbbbbbbbbbb", "Camel - Nimrodel").unwrap();
		let sp_a = Track::from_search_query(
			"Steve Reich",
			"Four Organs",
			"Steve Reich - Four Organs",
			Some(940),
			None,
		);
		let yt_c = Track::new("ccccccccccc", "Pink Floyd - Echoes").unwrap();

		let u = eval_union(vec![yt_a.clone(), yt_b.clone()], vec![sp_a.clone(), yt_c.clone()]);
		assert_eq!(u.len(), 3);

		let inter = eval_intersect(vec![yt_a.clone(), yt_b.clone()], vec![sp_a.clone(), yt_c.clone()]);
		assert_eq!(inter.len(), 1);
		assert_eq!(inter[0].id_str(), "aaaaaaaaaaa");

		let diff = eval_diff(vec![yt_a.clone(), yt_b.clone()], vec![sp_a.clone()]);
		assert_eq!(diff.len(), 1);
		assert_eq!(diff[0].id_str(), "bbbbbbbbbbb");

		let xor = eval_xor(vec![yt_a, yt_b], vec![sp_a, yt_c]);
		assert_eq!(xor.len(), 2);
		assert_eq!(xor[0].id_str(), "bbbbbbbbbbb");
		assert_eq!(xor[1].id_str(), "ccccccccccc");
	}
}
