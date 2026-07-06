//! エクイティ計算（ハンド対ハンド、全ボード厳密列挙）。
//!
//! 評価器 [`crate::eval`] を使い、残りデッキから 5 枚のボードを全列挙して勝率を出す。
//! これは**厳密なリファレンス／構成要素**。ソルバーの反復ループでは都度列挙せず
//! 事前計算テーブルを使う想定だが、その正しさをここで担保する。
//! 既知の対戦エクイティ（AA vs KK ≈ 82% 等）で評価器ごと検証できる。

// 勝敗カウントは最大でも C(48,5)=170万程度で f64 仮数に収まるため、
// 該当 lint をこのモジュールに限り許可する。
#![allow(clippy::cast_precision_loss)]

use crate::card::Card;
use crate::eval::evaluate;

/// 2枚 vs 2枚の、全ボード列挙によるヒーロー側エクイティ（win + tie/2）。
///
/// # Panics
/// 4枚のホールカードに重複がある場合 `debug` ビルドでパニックする。
#[must_use]
pub fn hand_vs_hand(hero: [Card; 2], villain: [Card; 2]) -> f64 {
    let dead = [hero[0], hero[1], villain[0], villain[1]];
    debug_assert!(
        {
            let mut idx: Vec<u8> = dead.iter().map(|c| c.index()).collect();
            idx.sort_unstable();
            idx.dedup();
            idx.len() == 4
        },
        "hole cards must be distinct"
    );

    // 残り 48 枚。
    let deck: Vec<Card> = (0..52u8)
        .map(|i| Card::from_index(i).unwrap())
        .filter(|c| !dead.contains(c))
        .collect();
    let n = deck.len();

    let mut hero_cards = [
        hero[0], hero[1], hero[0], hero[0], hero[0], hero[0], hero[0],
    ];
    let mut villain_cards = [
        villain[0], villain[1], villain[0], villain[0], villain[0], villain[0], villain[0],
    ];

    let mut wins = 0u64;
    let mut ties = 0u64;
    let mut total = 0u64;

    for i in 0..n - 4 {
        for j in i + 1..n - 3 {
            for k in j + 1..n - 2 {
                for l in k + 1..n - 1 {
                    for m in l + 1..n {
                        let board = [deck[i], deck[j], deck[k], deck[l], deck[m]];
                        hero_cards[2..7].copy_from_slice(&board);
                        villain_cards[2..7].copy_from_slice(&board);
                        let h = evaluate(&hero_cards);
                        let v = evaluate(&villain_cards);
                        match h.cmp(&v) {
                            std::cmp::Ordering::Greater => wins += 1,
                            std::cmp::Ordering::Equal => ties += 1,
                            std::cmp::Ordering::Less => {}
                        }
                        total += 1;
                    }
                }
            }
        }
    }

    (wins as f64 + ties as f64 / 2.0) / total as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Card;
    use std::str::FromStr;

    fn cards(s: &str) -> [Card; 2] {
        let v: Vec<Card> = s
            .split_whitespace()
            .map(|c| Card::from_str(c).unwrap())
            .collect();
        [v[0], v[1]]
    }

    #[test]
    fn aces_beat_kings_about_82_percent() {
        // AhAd vs KhKd の厳密値（win 82.36% + tie 0.55% → equity 82.64%）。
        // スート構成により 81.9〜82.6% の幅があり、これはこの特定札の正確値。
        let eq = hand_vs_hand(cards("Ah Ad"), cards("Kh Kd"));
        assert!((eq - 0.8264).abs() < 0.001, "AA vs KK equity {eq}");
    }

    #[test]
    fn aks_vs_qq_is_slight_underdog() {
        // AKs はクラシックなコインフリップ（やや不利）。約 46.6%。
        let eq = hand_vs_hand(cards("As Ks"), cards("Qh Qd"));
        assert!((eq - 0.466).abs() < 0.01, "AKs vs QQ equity {eq}");
    }

    #[test]
    fn mirror_matchup_is_even() {
        // 同形（スートだけ違う AK 同士）はちょうど 50%。
        let eq = hand_vs_hand(cards("Ah Kh"), cards("As Ks"));
        assert!((eq - 0.5).abs() < 1e-9, "AK vs AK equity {eq}");
    }
}
