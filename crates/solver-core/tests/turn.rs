//! turn ソルバー（turn+river joint vectorized CFR）の検証。
//!
//! - A: 強制チェックダウン（両ストリートでベットなし）→ ゲーム価値が
//!   「ポット × 1カードランナウトのエクイティ」に厳密一致（チャンス層・正規化・
//!   リバー別強さ表・ショーダウンを独立計算で検証）
//! - B: ベッティングを含む turn+river でも exploitability が 0 に収束

use solver_core::card::Card;
use solver_core::eval::evaluate;
use solver_core::{BetConfig, TurnSpot};
use std::str::FromStr;
use std::time::Instant;

fn card(s: &str) -> Card {
    Card::from_str(s).unwrap()
}

fn board4(s: &str) -> [Card; 4] {
    let v: Vec<Card> = s.split_whitespace().map(card).collect();
    [v[0], v[1], v[2], v[3]]
}

fn mask_of(a: Card, b: Card) -> u64 {
    (1u64 << a.index()) | (1u64 << b.index())
}

fn combo_idx(pairs: &[(Card, Card)], a: &str, b: &str) -> usize {
    let m = mask_of(card(a), card(b));
    pairs
        .iter()
        .position(|&(x, y)| mask_of(x, y) == m)
        .expect("combo not found (on board?)")
}

fn range_from(pairs: &[(Card, Card)], hands: &[(&str, &str)]) -> Vec<f64> {
    let mut r = vec![0.0; pairs.len()];
    for &(a, b) in hands {
        r[combo_idx(pairs, a, b)] = 1.0;
    }
    r
}

fn no_bet() -> BetConfig {
    BetConfig {
        bet_fractions: vec![],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    }
}

/// 1カードランナウト（リバー1枚）のヒーローエクイティを独立計算する。
fn one_card_equity(b: [Card; 4], hero: [Card; 2], villain: [Card; 2]) -> f64 {
    let dead = mask_of(b[0], b[1])
        | mask_of(b[2], b[3])
        | mask_of(hero[0], hero[1])
        | mask_of(villain[0], villain[1]);
    let mut win = 0.0;
    let mut tie = 0.0;
    let mut total = 0.0;
    for r in 0..52u8 {
        if dead & (1u64 << r) != 0 {
            continue;
        }
        let rc = Card::from_index(r).unwrap();
        let h = evaluate(&[hero[0], hero[1], b[0], b[1], b[2], b[3], rc]);
        let v = evaluate(&[villain[0], villain[1], b[0], b[1], b[2], b[3], rc]);
        match h.cmp(&v) {
            std::cmp::Ordering::Greater => win += 1.0,
            std::cmp::Ordering::Equal => tie += 1.0,
            std::cmp::Ordering::Less => {}
        }
        total += 1.0;
    }
    (win + tie / 2.0) / total
}

#[test]
fn forced_checkdown_equals_pot_times_equity() {
    let b = board4("2c 7d 9h Js");
    let pairs = TurnSpot::enumerate_combos(b);
    // 単一コンボ同士。両ストリート check-check 強制（ベットなし）。
    let hero = [card("Ah"), card("Ad")]; // ペアのエース（ボードにAなし→オーバーペア）
    let villain = [card("Kh"), card("Kd")];
    let r0 = range_from(&pairs, &[("Ah", "Ad")]);
    let r1 = range_from(&pairs, &[("Kh", "Kd")]);
    let pot = 10.0;
    let spot = TurnSpot::new(b, pot, 100.0, r0, r1, no_bet());
    let sol = spot.solve(1);

    let eq = one_card_equity(b, hero, villain);
    assert!(
        (sol.game_value - pot * eq).abs() < 1e-9,
        "value {} vs pot*equity {}",
        sol.game_value,
        pot * eq
    );
    assert!(sol.exploitability.abs() < 1e-9, "no decisions → 0 expl");
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn perf_full_range_turn() {
    // フルレンジ（1128コンボ）同士・リバー44ランナウト並列。反復あたりの実時間を計測。
    let b = board4("2c 7d 9h Js");
    let pairs = TurnSpot::enumerate_combos(b);
    let full = vec![1.0; pairs.len()];
    let cfg = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = TurnSpot::new(b, 10.0, 100.0, full.clone(), full, cfg);
    let iters: u32 = 30;
    let t0 = Instant::now();
    let sol = spot.solve(iters as usize);
    let dt = t0.elapsed();
    eprintln!(
        "full-range turn: {} iters in {:?} ({:?}/iter), value={:.4} expl={:.5}",
        iters,
        dt,
        dt / iters,
        sol.game_value,
        sol.exploitability
    );
}

#[test]
fn betting_turn_converges() {
    let b = board4("2c 7d 9h Js");
    let pairs = TurnSpot::enumerate_combos(b);
    let r0 = range_from(&pairs, &[("Ah", "Ad"), ("Kh", "Kd"), ("8c", "8d")]);
    let r1 = range_from(&pairs, &[("Ac", "Qs"), ("Th", "Td"), ("6h", "6d")]);
    let cfg = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = TurnSpot::new(b, 10.0, 100.0, r0, r1, cfg);
    let sol = spot.solve(150);
    eprintln!(
        "turn betting: value={:.5} expl={:.6}",
        sol.game_value, sol.exploitability
    );
    assert!(
        sol.exploitability < 1e-2,
        "turn exploitability too high: {}",
        sol.exploitability
    );
}
