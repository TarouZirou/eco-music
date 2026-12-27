//! 再生順序の組み立て。`core.py` の `ordered` 相当（非破壊・置換順列）。

use rand::Rng;

/// 入力の順序を変えずに、必要ならシャッフルしたコピーを返す。
pub fn ordered<T: Clone>(tracks: &[T], shuffle: bool, rng: &mut impl Rng) -> Vec<T> {
	let mut result = tracks.to_vec();
	if shuffle {
		use rand::seq::SliceRandom;
		result.shuffle(rng);
	}
	result
}

/// `chosen` と等価な最初の要素を先頭へ移動する。
/// 元リストに同じ曲が複数あっても、出現回数は変えない。
pub fn promote_to_front<T: PartialEq>(tracks: &mut Vec<T>, chosen: &T) {
	if let Some(pos) = tracks.iter().position(|t| t == chosen) {
		let item = tracks.remove(pos);
		tracks.insert(0, item);
	}
}

/// 要素本体を複製せず、インデックス列だけで再生順（置換順列）を組み立てる。
/// - シャッフル ON 時: ランダム置換し、`selected` があれば先頭へ移動する。
/// - シャッフル OFF 時: `selected` (`n`) があれば `n, n+1, n+2, ..., len-1, 0, ..., n-1` の順に並べる。
pub fn ordered_indices(
	len: usize,
	shuffle: bool,
	selected: Option<usize>,
	rng: &mut impl Rng,
) -> Vec<usize> {
	let mut indices: Vec<usize> = (0..len).collect();
	if shuffle {
		use rand::seq::SliceRandom;
		indices.shuffle(rng);
		if let Some(sel) = selected.filter(|&i| i < len)
			&& let Some(pos) = indices.iter().position(|&i| i == sel)
		{
			indices.remove(pos);
			indices.insert(0, sel);
		}
	} else if let Some(sel) = selected.filter(|&i| i < len) {
		indices.rotate_left(sel);
	}
	indices
}

#[cfg(test)]
mod tests {
	use super::*;
	use rand::SeedableRng;
	use rand::rngs::StdRng;

	#[test]
	fn shuffle_is_permutation_and_leaves_source() {
		let values: Vec<u32> = (0..50).collect();
		let out = ordered(&values, true, &mut StdRng::seed_from_u64(7));
		let mut sorted = out.clone();
		sorted.sort();
		assert_eq!(sorted, values);
		assert_ne!(out, values);
		assert_eq!(values, (0..50).collect::<Vec<u32>>());
	}

	#[test]
	fn ordered_without_shuffle_keeps_order() {
		let values = vec![3u32, 1, 2];
		assert_eq!(
			ordered(&values, false, &mut StdRng::seed_from_u64(1)),
			values
		);
	}

	#[test]
	fn selected_first_preserves_duplicate_occurrences() {
		// Java CoreTest.selectedFirstPreservesDuplicateOccurrences と同じ要求
		let source = vec!["A", "B", "A", "C"];
		let mut shuffled = ordered(&source, true, &mut StdRng::seed_from_u64(5));
		let chosen = source[2];
		promote_to_front(&mut shuffled, &chosen);
		assert_eq!(shuffled[0], "A");
		assert_eq!(shuffled.iter().filter(|t| **t == "A").count(), 2);
		assert_eq!(shuffled.len(), 4);
		assert_eq!(source, vec!["A", "B", "A", "C"]);
		let mut sorted = shuffled.clone();
		sorted.sort();
		let mut want = source.clone();
		want.sort();
		assert_eq!(sorted, want);
	}

	#[test]
	fn ordered_indices_is_permutation_with_selected_front() {
		let out = ordered_indices(100, true, Some(42), &mut StdRng::seed_from_u64(9));
		assert_eq!(out.len(), 100);
		assert_eq!(out[0], 42);
		let mut sorted = out;
		sorted.sort();
		assert_eq!(sorted, (0..100).collect::<Vec<usize>>());
	}

	#[test]
	fn ordered_indices_without_shuffle_advances_n_to_n_plus_1() {
		let out = ordered_indices(6, false, Some(3), &mut StdRng::seed_from_u64(1));
		assert_eq!(out, vec![3, 4, 5, 0, 1, 2]);
	}
}
