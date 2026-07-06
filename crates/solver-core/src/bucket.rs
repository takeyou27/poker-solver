//! カード抽象化（バケッティング）のユーティリティ。
//!
//! コンボを役の強さでソートし、`k` 個の連続グループ（昇順・同強さは同バケット）へ割り当てる。
//! バケッティングはコンボ次元を圧縮して解を高速化するが、**カード除去（ブロッカー）を壊す**
//! ロスありの近似。精度劣化は厳密ソルバーを ground truth に実測する（[`crate::river`] のハーネス）。

#![allow(clippy::cast_precision_loss)]
// rank/target は非負・有界で usize への切り捨ては意図的。
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

/// 役の強さ `strength`（コンボごと）を、強さ昇順に `k` 個のバケットへ割り当てる。
/// 返り値はコンボごとのバケットID（0=最弱）。同強さのコンボは必ず同バケット。
///
/// # Panics
/// `k == 0` のときパニックする。
#[must_use]
pub fn strength_buckets(strength: &[u32], k: usize) -> Vec<usize> {
    assert!(k >= 1, "need at least 1 bucket");
    let n = strength.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| strength[i]);

    let target = (n as f64 / k as f64).max(1.0);
    let mut bucket = vec![0usize; n];
    let mut prev_b = 0usize;
    for (rank, &i) in order.iter().enumerate() {
        if rank > 0 && strength[i] == strength[order[rank - 1]] {
            // 同強さは直前と同じバケット（タイは割らない）。
            bucket[i] = prev_b;
        } else {
            let by_pos = ((rank as f64 / target) as usize).min(k - 1);
            prev_b = by_pos.max(prev_b); // 単調非減少
            bucket[i] = prev_b;
        }
    }
    bucket
}

/// 使用されたバケット数（最大ID+1）。
#[must_use]
pub fn buckets_used(buckets: &[usize]) -> usize {
    buckets.iter().copied().max().map_or(0, |m| m + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotone_and_ties_together() {
        let strength = [10u32, 10, 20, 30, 30, 30, 40];
        let b = strength_buckets(&strength, 3);
        // 同強さ → 同バケット。
        assert_eq!(b[0], b[1], "strength 10 ties");
        assert_eq!(b[3], b[4], "strength 30 ties");
        assert_eq!(b[4], b[5], "strength 30 ties");
        // 強い方が大きいバケット。
        assert!(b[0] <= b[2]);
        assert!(b[2] <= b[3]);
        assert!(b[3] <= b[6]);
        assert!(buckets_used(&b) <= 3);
    }

    #[test]
    fn k_equals_n_gives_distinct_when_all_unique() {
        let strength = [1u32, 2, 3, 4, 5];
        let b = strength_buckets(&strength, 5);
        assert_eq!(buckets_used(&b), 5, "all distinct strengths → n buckets");
    }

    #[test]
    fn single_bucket() {
        let strength = [5u32, 1, 9, 3];
        let b = strength_buckets(&strength, 1);
        assert!(b.iter().all(|&x| x == 0));
        assert_eq!(buckets_used(&b), 1);
    }

    #[test]
    fn monotone_in_strength() {
        let strength = [50u32, 10, 30, 20, 40];
        let b = strength_buckets(&strength, 3);
        // strength[i] < strength[j] → bucket[i] <= bucket[j]
        for i in 0..strength.len() {
            for j in 0..strength.len() {
                if strength[i] < strength[j] {
                    assert!(b[i] <= b[j], "bucket must be monotone in strength");
                }
            }
        }
    }
}
