//! スート同型（カノニカル化）。
//!
//! ポーカーはスートのラベルに不変（4スートを入れ替えても戦略的に同一）。この性質を使い、
//! カード集合（ボード等）を **24通りのスート順列の中で最小表現** へ正規化する。
//! 用途：
//! - リバー/ターンのランナウト同型による計算削減（同型な配布は1回だけ解く）
//! - 保存時のボードのキー化（カノニカルボード → オフセット索引）
//! - フロップ 1,755 圧縮
//!
//! 既知の不変量で検証できる：1枚→13、2枚→169、フロップ(3枚)→1,755 のカノニカル形。

use std::collections::{HashMap, HashSet};

use crate::card::{Card, Suit};

fn combo_mask(a: Card, b: Card) -> u64 {
    (1u64 << a.index()) | (1u64 << b.index())
}

/// 4スートの全順列（24通り）。`perm[s]` は元スート index `s` の写像先。
#[must_use]
pub fn suit_permutations() -> Vec<[u8; 4]> {
    let mut perms = Vec::with_capacity(24);
    permute([0u8, 1, 2, 3], 0, &mut [0u8; 4], &mut perms);
    perms
}

fn permute(items: [u8; 4], pos: usize, used_mask_acc: &mut [u8; 4], out: &mut Vec<[u8; 4]>) {
    // pos まで埋めた used_mask_acc を使って残りを並べる素朴な順列生成。
    if pos == 4 {
        out.push(*used_mask_acc);
        return;
    }
    for it in items {
        if used_mask_acc[..pos].contains(&it) {
            continue;
        }
        used_mask_acc[pos] = it;
        permute(items, pos + 1, used_mask_acc, out);
    }
}

/// カード `c` にスート順列 `perm` を適用（ランクは不変、スートのみ写像）。
#[must_use]
pub fn apply_perm(c: Card, perm: [u8; 4]) -> Card {
    let new_suit = Suit::from_index(perm[c.suit().index() as usize]).expect("perm in 0..4");
    Card::new(c.rank(), new_suit)
}

/// カード集合をスート同型のカノニカル形へ。返り値はカードインデックス昇順。
///
/// 全24順列を試し、「ソート済みカードインデックス列が辞書順最小」になる表現を選ぶ。
#[must_use]
pub fn canonicalize(cards: &[Card]) -> Vec<Card> {
    canonical_with_perm(cards).0
}

/// カノニカル形と、それを達成するスート順列を返す。
///
/// 複数の順列が同じ最小形を与える場合は最初に見つかったものを返す。
///
/// # Panics
/// 入力が空の場合などは想定しない（順列は常に存在し、インデックスは 0..52）。
#[must_use]
pub fn canonical_with_perm(cards: &[Card]) -> (Vec<Card>, [u8; 4]) {
    let mut best: Option<(Vec<u8>, [u8; 4])> = None;
    for perm in suit_permutations() {
        let mut mapped: Vec<u8> = cards.iter().map(|&c| apply_perm(c, perm).index()).collect();
        mapped.sort_unstable();
        match &best {
            Some((b, _)) if *b <= mapped => {}
            _ => best = Some((mapped, perm)),
        }
    }
    let (idx, perm) = best.expect("at least one permutation");
    let cards = idx
        .into_iter()
        .map(|i| Card::from_index(i).expect("valid index"))
        .collect();
    (cards, perm)
}

/// 全 C(52,3) フロップをスート同型でカノニカル化した 1,755 種を返す
/// （各ボードはカードインデックス昇順、結果も昇順）。
///
/// ブループリント全解はこの 1,755 フロップだけ解けばよい（プリフロレンジがスート対称なため
/// ロスレス）。非カノニカルなフロップの解は、カノニカル形＋スート順列から
/// [`combo_remap`] で復元できる。
// カードインデックスは常に 0..52 でパニックしない。
#[allow(clippy::missing_panics_doc)]
#[must_use]
pub fn canonical_flops() -> Vec<[Card; 3]> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in 0..52u8 {
        let ca = Card::from_index(a).unwrap();
        for b in (a + 1)..52u8 {
            let cb = Card::from_index(b).unwrap();
            for c in (b + 1)..52u8 {
                let cc = Card::from_index(c).unwrap();
                let canon = canonicalize(&[ca, cb, cc]);
                let key = [canon[0].index(), canon[1].index(), canon[2].index()];
                if seen.insert(key) {
                    out.push([canon[0], canon[1], canon[2]]);
                }
            }
        }
    }
    out.sort_by_key(|f| [f[0].index(), f[1].index(), f[2].index()]);
    out
}

/// スート順列 `perm` の下での各コンボの写像先インデックスを返す。
/// `remap[i]` は、`combos[i]` の2枚にスート置換を適用したコンボの `combos` 内インデックス。
///
/// `perm` がボードを固定する順列なら、ボード除外後の `combos` 集合は自身へ写るため
/// 全コンボの写像先が存在する（カノニカルフロップ解 → 実フロップ解の復元に使う）。
///
/// # Panics
/// `perm` 適用後のコンボが `combos` に存在しない場合パニックする。
#[must_use]
pub fn combo_remap(perm: [u8; 4], combos: &[(Card, Card)]) -> Vec<usize> {
    let mut index = HashMap::with_capacity(combos.len());
    for (i, &(a, b)) in combos.iter().enumerate() {
        index.insert(combo_mask(a, b), i);
    }
    combos
        .iter()
        .map(|&(a, b)| {
            let m = combo_mask(apply_perm(a, perm), apply_perm(b, perm));
            *index
                .get(&m)
                .expect("permuted combo must exist for board-fixing perm")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_cards() -> Vec<Card> {
        (0..52u8).map(|i| Card::from_index(i).unwrap()).collect()
    }

    /// 単純な組み合わせ列挙＋カノニカル化（テスト用）。
    fn rec(
        start: usize,
        depth: usize,
        k: usize,
        combo: &mut Vec<usize>,
        cards: &[Card],
        seen: &mut HashSet<Vec<u8>>,
    ) {
        if depth == k {
            let set: Vec<Card> = combo.iter().map(|&i| cards[i]).collect();
            let canon: Vec<u8> = canonicalize(&set).iter().map(|c| c.index()).collect();
            seen.insert(canon);
            return;
        }
        for i in start..cards.len() {
            combo[depth] = i;
            rec(i + 1, depth + 1, k, combo, cards, seen);
        }
    }

    /// k枚の全組み合わせをカノニカル化し、distinct 数を数える。
    fn canonical_count(k: usize) -> usize {
        let cards = all_cards();
        let mut seen = HashSet::new();
        let mut combo = vec![0usize; k];
        rec(0, 0, k, &mut combo, &cards, &mut seen);
        seen.len()
    }

    #[test]
    fn there_are_24_suit_permutations() {
        let perms = suit_permutations();
        assert_eq!(perms.len(), 24);
        let unique: HashSet<_> = perms.iter().copied().collect();
        assert_eq!(unique.len(), 24);
    }

    #[test]
    fn canonical_one_card_count_is_13() {
        assert_eq!(canonical_count(1), 13);
    }

    #[test]
    fn canonical_two_card_count_is_169() {
        assert_eq!(canonical_count(2), 169);
    }

    #[test]
    fn canonical_flop_count_is_1755() {
        assert_eq!(canonical_count(3), 1755);
    }

    #[test]
    fn canonical_flops_returns_1755_unique() {
        let flops = canonical_flops();
        assert_eq!(flops.len(), 1755);
        let unique: HashSet<_> = flops
            .iter()
            .map(|f| [f[0].index(), f[1].index(), f[2].index()])
            .collect();
        assert_eq!(unique.len(), 1755);
        // 各要素がカノニカル（自身のカノニカル形と一致）。
        for f in &flops {
            assert_eq!(canonicalize(f), f.to_vec());
        }
    }

    #[test]
    fn combo_remap_identity_and_bijection() {
        // 全 C(52,2)=1326 コンボ集合では任意のスート順列が集合内へ写る。
        let mut combos: Vec<(Card, Card)> = Vec::new();
        for a in 0..52u8 {
            for b in (a + 1)..52u8 {
                combos.push((Card::from_index(a).unwrap(), Card::from_index(b).unwrap()));
            }
        }
        assert_eq!(combos.len(), 1326);

        // 恒等順列 → remap は恒等。
        let id = combo_remap([0, 1, 2, 3], &combos);
        assert!(id.iter().enumerate().all(|(i, &x)| i == x));

        // 非自明順列（h<->s）→ 全単射かつ恒等でない。
        let swap = combo_remap([0, 1, 3, 2], &combos);
        let mut sorted = swap.clone();
        sorted.sort_unstable();
        assert!(
            sorted.iter().enumerate().all(|(i, &x)| i == x),
            "remap must be a bijection"
        );
        assert!(
            swap.iter().enumerate().any(|(i, &x)| i != x),
            "swap must move some combos"
        );
        // 二重適用で恒等に戻る（h<->s は対合）。
        for (i, &x) in swap.iter().enumerate() {
            assert_eq!(swap[x], i);
        }
    }

    #[test]
    fn canonicalize_is_idempotent() {
        // カノニカル形をさらにカノニカル化しても変わらない。
        let cards = [
            Card::from_index(5).unwrap(),
            Card::from_index(20).unwrap(),
            Card::from_index(40).unwrap(),
        ];
        let c1 = canonicalize(&cards);
        let c2 = canonicalize(&c1);
        assert_eq!(c1, c2);
    }

    #[test]
    fn canonicalize_is_permutation_invariant() {
        // 任意のスート順列を適用してもカノニカル形は同じ。
        let cards = [
            Card::from_index(3).unwrap(),
            Card::from_index(17).unwrap(),
            Card::from_index(29).unwrap(),
        ];
        let base = canonicalize(&cards);
        for perm in suit_permutations() {
            let permuted: Vec<Card> = cards.iter().map(|&c| apply_perm(c, perm)).collect();
            assert_eq!(canonicalize(&permuted), base);
        }
    }
}
