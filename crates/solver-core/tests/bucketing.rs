//! バケッティング精度の実測ハーネス（river を厳密解 ground truth に）。
//!
//! 同一バケットのコンボに「レンジ加重平均した厳密戦略」を強制し、その戦略を
//! **実ゲーム（カード除去あり）** で best-response 評価して、exploitability・EVロス・
//! アクション変化率を k（バケット数）の関数として測る。

use solver_core::card::Card;
use solver_core::{BetConfig, RiverSpot};
use std::str::FromStr;

fn card(s: &str) -> Card {
    Card::from_str(s).unwrap()
}

fn board(s: &str) -> [Card; 5] {
    let v: Vec<Card> = s.split_whitespace().map(card).collect();
    [v[0], v[1], v[2], v[3], v[4]]
}

fn no_raise(bet_fractions: Vec<f64>) -> BetConfig {
    BetConfig {
        bet_fractions,
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    }
}

/// ボード上にない指定ランクのコンボに重み1を置く（広めのレンジ）。
fn rank_range(pairs: &[(Card, Card)], ranks: &[char]) -> Vec<f64> {
    let mut r = vec![0.0; pairs.len()];
    for (i, &(a, b)) in pairs.iter().enumerate() {
        if ranks.contains(&a.rank().to_char()) || ranks.contains(&b.rank().to_char()) {
            r[i] = 1.0;
        }
    }
    r
}

fn spot() -> RiverSpot {
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    // 広めのレンジ（多数のコンボが有効＝ブロッカー効果が見える）。
    let r0 = rank_range(&pairs, &['A', 'K', 'Q', 'J', 'T', '9']);
    let r1 = rank_range(&pairs, &['A', 'K', 'Q', 'J', 'T', '8']);
    RiverSpot::new(b, 10.0, 100.0, r0, r1, no_raise(vec![0.75]))
}

#[test]
fn bucketing_accuracy_sweep() {
    let spot = spot();
    let ks = [1usize, 2, 4, 8, 16, 32, 64];
    let metrics = spot.measure_bucketing_sweep(3000, &ks);

    eprintln!("k_req | buckets | expl_exact(%pot) | expl_bucketed(%pot) | EVロス(bb) | flip(%)");
    for m in &metrics {
        eprintln!(
            "{:>5} | {:>7} | {:>6.3} | {:>6.3} | {:>+7.4} | {:>5.1}",
            m.k_requested,
            m.buckets_used,
            100.0 * m.exploit_exact / m.pot,
            100.0 * m.exploit_bucketed / m.pot,
            m.value_bucketed - m.value_exact,
            100.0 * m.action_flip_rate,
        );
    }

    // 厳密解は収束している（ハーネスの eval_profile も妥当）。
    for m in &metrics {
        assert!(
            m.exploit_exact < 0.02 * m.pot,
            "exact should be ~0: {}",
            m.exploit_exact
        );
        assert!(m.exploit_bucketed >= -1e-9);
    }
    // 粗いバケット（k=1）は細かいバケット（k=64）より搾取されやすい。
    let coarse = metrics.first().unwrap();
    let fine = metrics.last().unwrap();
    assert!(
        coarse.exploit_bucketed >= fine.exploit_bucketed,
        "coarser must not be less exploitable: k1={} k64={}",
        coarse.exploit_bucketed,
        fine.exploit_bucketed
    );
    // 粗いほどアクション変化が多い。
    assert!(coarse.action_flip_rate >= fine.action_flip_rate);
}
