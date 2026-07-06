//! ハンド評価器（7枚 → 比較可能なスコア）。
//!
//! まずは**正しさ優先**の実装。スコアは `u32` で「大きいほど強い」。
//! 役カテゴリ（上位ビット）＋タイブレーク用ランク（下位 4bit×最大5）で全順序を作る。
//! ホットパスなので perfect-hash 化は後段の最適化に回すが、その差し替え先の
//! 基準（リファレンス実装）としてテストで固定しておく。

use crate::card::Card;

/// 役カテゴリ。値が大きいほど強い。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Category {
    HighCard = 0,
    Pair = 1,
    TwoPair = 2,
    Trips = 3,
    Straight = 4,
    Flush = 5,
    FullHouse = 6,
    Quads = 7,
    StraightFlush = 8,
}

/// 比較可能なハンド強度。`u32` を内包し、`Ord` がそのまま強さの順序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HandRank(u32);

impl HandRank {
    /// このハンドの役カテゴリ。
    #[must_use]
    pub fn category(self) -> Category {
        match (self.0 >> 20) & 0xF {
            0 => Category::HighCard,
            1 => Category::Pair,
            2 => Category::TwoPair,
            3 => Category::Trips,
            4 => Category::Straight,
            5 => Category::Flush,
            6 => Category::FullHouse,
            7 => Category::Quads,
            8 => Category::StraightFlush,
            _ => unreachable!(),
        }
    }

    /// 生のスコア値（デバッグ用）。
    #[must_use]
    pub fn raw(self) -> u32 {
        self.0
    }
}

/// カテゴリとタイブレークランク（最上位から最大5個）からスコアを作る。
fn score(category: Category, ranks: &[u8]) -> HandRank {
    debug_assert!(ranks.len() <= 5);
    let mut packed: u32 = 0;
    for &r in ranks {
        debug_assert!(r < 13);
        packed = (packed << 4) | u32::from(r);
    }
    HandRank((u32::from(category as u8) << 20) | packed)
}

/// 13bit のランクマスクから最高ストレートのトップランク index を返す。
/// ホイール（A-2-3-4-5）は high=3（5）として扱う。
fn highest_straight(rank_mask: u16) -> Option<u8> {
    // 通常のストレート: high を 12(A) から 4(6) まで見て 5連続を判定。
    for high in (4..=12u8).rev() {
        let window = 0b1_1111u16 << (high - 4);
        if rank_mask & window == window {
            return Some(high);
        }
    }
    // ホイール: A(12),5(3),4(2),3(1),2(0)。
    let wheel = (1u16 << 12) | 0b0_1111;
    if rank_mask & wheel == wheel {
        return Some(3);
    }
    None
}

/// 7枚（または5〜7枚）のカードからハンド強度を評価する。
///
/// # Panics
/// 入力が5〜7枚でない場合 `debug` ビルドでパニックする。
#[must_use]
pub fn evaluate(cards: &[Card]) -> HandRank {
    debug_assert!((5..=7).contains(&cards.len()), "expected 5..=7 cards");

    let mut rank_count = [0u8; 13];
    let mut suit_mask = [0u16; 4]; // スートごとのランクマスク
    let mut all_mask = 0u16;
    for &c in cards {
        let r = c.rank().index();
        let s = c.suit().index() as usize;
        rank_count[r as usize] += 1;
        suit_mask[s] |= 1u16 << r;
        all_mask |= 1u16 << r;
    }

    // 1. ストレートフラッシュ
    let mut best_sf: Option<u8> = None;
    for &mask in &suit_mask {
        if mask.count_ones() >= 5 {
            if let Some(high) = highest_straight(mask) {
                best_sf = Some(best_sf.map_or(high, |b| b.max(high)));
            }
        }
    }
    if let Some(high) = best_sf {
        return score(Category::StraightFlush, &[high]);
    }

    // ランクを高い順に並べたヘルパー（重複度別）。
    let ranks_desc = |min_count: u8| -> Vec<u8> {
        (0..13u8)
            .rev()
            .filter(|&r| rank_count[r as usize] >= min_count)
            .collect()
    };
    // 指定ランクを除いた上位 n ランク（キッカー）。
    let kickers = |exclude: &[u8], n: usize| -> Vec<u8> {
        (0..13u8)
            .rev()
            .filter(|&r| rank_count[r as usize] > 0 && !exclude.contains(&r))
            .take(n)
            .collect()
    };

    let quads = ranks_desc(4);
    let trips = ranks_desc(3);
    let pairs = ranks_desc(2);

    // 2. クアッズ
    if let Some(&q) = quads.first() {
        let k = kickers(&[q], 1);
        return score(Category::Quads, &[q, k[0]]);
    }

    // 3. フルハウス（トリップ + ペア。2セット目のトリップはペア扱い）
    if let Some(&t) = trips.first() {
        // ペア候補 = トリップ以外で count>=2 の最高ランク
        if let Some(&p) = pairs.iter().find(|&&r| r != t) {
            return score(Category::FullHouse, &[t, p]);
        }
    }

    // 4. フラッシュ
    for &mask in &suit_mask {
        if mask.count_ones() >= 5 {
            let top5: Vec<u8> = (0..13u8)
                .rev()
                .filter(|&r| mask & (1 << r) != 0)
                .take(5)
                .collect();
            return score(Category::Flush, &top5);
        }
    }

    // 5. ストレート
    if let Some(high) = highest_straight(all_mask) {
        return score(Category::Straight, &[high]);
    }

    // 6. トリップス
    if let Some(&t) = trips.first() {
        let k = kickers(&[t], 2);
        return score(Category::Trips, &[t, k[0], k[1]]);
    }

    // 7. ツーペア
    if pairs.len() >= 2 {
        let (p1, p2) = (pairs[0], pairs[1]);
        let k = kickers(&[p1, p2], 1);
        return score(Category::TwoPair, &[p1, p2, k[0]]);
    }

    // 8. ワンペア
    if let Some(&p) = pairs.first() {
        let k = kickers(&[p], 3);
        return score(Category::Pair, &[p, k[0], k[1], k[2]]);
    }

    // 9. ハイカード
    let top5 = kickers(&[], 5);
    score(Category::HighCard, &top5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Card;
    use std::str::FromStr;

    fn hand(cards: &str) -> HandRank {
        let parsed: Vec<Card> = cards
            .split_whitespace()
            .map(|s| Card::from_str(s).unwrap())
            .collect();
        evaluate(&parsed)
    }

    #[test]
    fn category_detection() {
        assert_eq!(hand("As Ks Qs Js Ts").category(), Category::StraightFlush);
        assert_eq!(hand("Ah Ad Ac As Kd").category(), Category::Quads);
        assert_eq!(hand("Ah Ad Ac Kh Kd").category(), Category::FullHouse);
        assert_eq!(hand("Ah Kh Qh Jh 9h").category(), Category::Flush);
        assert_eq!(hand("9h 8d 7c 6s 5h").category(), Category::Straight);
        assert_eq!(hand("Ah Ad Ac Kh Qd").category(), Category::Trips);
        assert_eq!(hand("Ah Ad Kh Kd Qc").category(), Category::TwoPair);
        assert_eq!(hand("Ah Ad Kh Qd Jc").category(), Category::Pair);
        assert_eq!(hand("Ah Kd Qh Jd 9c").category(), Category::HighCard);
    }

    #[test]
    fn wheel_straight_is_five_high() {
        let wheel = hand("Ah 2d 3c 4s 5h");
        assert_eq!(wheel.category(), Category::Straight);
        // 6-high ストレートより弱い。
        let six_high = hand("2h 3d 4c 5s 6h");
        assert!(six_high > wheel);
    }

    #[test]
    fn category_ordering_is_strict() {
        let ordered = [
            hand("Ah Kd Qh Jd 9c"), // high card
            hand("2h 2d Kh Qd Jc"), // pair
            hand("2h 2d 3h 3d Jc"), // two pair
            hand("2h 2d 2c Kh Qd"), // trips
            hand("2h 3d 4c 5s 6h"), // straight
            hand("Ah Kh Qh Jh 9h"), // flush
            hand("2h 2d 2c 3h 3d"), // full house
            hand("2h 2d 2c 2s Kd"), // quads
            hand("9h 8h 7h 6h 5h"), // straight flush
        ];
        for w in ordered.windows(2) {
            assert!(w[0] < w[1], "ordering broke: {:?} !< {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn seven_card_picks_best_five() {
        // 7枚: フラッシュ完成（スペード5枚）+ ペア。フラッシュが選ばれる。
        let h = hand("As Ks Qs 2s 7s Ah 7d");
        assert_eq!(h.category(), Category::Flush);
    }

    #[test]
    fn kicker_matters() {
        // 同じトップペア(A)、キッカー K vs Q。
        let better = hand("Ah Ad Kh Qd 9c");
        let worse = hand("As Ac Qs Jd 9h");
        assert!(better > worse);
    }

    #[test]
    fn higher_quads_win() {
        let aces = hand("Ah Ad Ac As 2d");
        let kings = hand("Kh Kd Kc Ks Ad");
        assert!(aces > kings);
    }

    #[test]
    fn full_house_compares_trips_first() {
        let aces_full = hand("Ah Ad Ac Kh Kd");
        let kings_full = hand("Kh Kd Kc Ah Ad");
        assert!(aces_full > kings_full);
    }
}
