//! flop ソルバー（flop+turn+river joint vectorized CFR、2段チャンス）の検証。
//!
//! - A: 強制チェックダウン → ゲーム価値が「ポット × 2カードランナウトのエクイティ」に厳密一致
//!   （2段チャンス・正規化 45/44・完成ボード強さ表・ショーダウンを独立計算で検証）
//! - B: ベッティングを含む flop+turn+river でも exploitability が 0 に収束

use solver_core::card::Card;
use solver_core::eval::evaluate;
use solver_core::{BetConfig, FlopSpot};
use std::str::FromStr;
use std::time::Instant;

fn card(s: &str) -> Card {
    Card::from_str(s).unwrap()
}

fn board3(s: &str) -> [Card; 3] {
    let v: Vec<Card> = s.split_whitespace().map(card).collect();
    [v[0], v[1], v[2]]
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

fn range_from(pairs: &[(Card, Card)], hands: &[(&str, &str)]) -> Vec<f32> {
    let mut r = vec![0.0f32; pairs.len()];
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

/// 2カードランナウト（turn+river）のヒーローエクイティを独立計算する。
fn two_card_equity(b: [Card; 3], hero: [Card; 2], villain: [Card; 2]) -> f64 {
    let dead = (1u64 << b[0].index())
        | (1u64 << b[1].index())
        | (1u64 << b[2].index())
        | mask_of(hero[0], hero[1])
        | mask_of(villain[0], villain[1]);
    let live: Vec<u8> = (0..52u8).filter(|&i| dead & (1u64 << i) == 0).collect();
    let mut win = 0.0;
    let mut tie = 0.0;
    let mut total = 0.0;
    for (i, &t) in live.iter().enumerate() {
        for &r in &live[i + 1..] {
            let tc = Card::from_index(t).unwrap();
            let rc = Card::from_index(r).unwrap();
            let h = evaluate(&[hero[0], hero[1], b[0], b[1], b[2], tc, rc]);
            let v = evaluate(&[villain[0], villain[1], b[0], b[1], b[2], tc, rc]);
            match h.cmp(&v) {
                std::cmp::Ordering::Greater => win += 1.0,
                std::cmp::Ordering::Equal => tie += 1.0,
                std::cmp::Ordering::Less => {}
            }
            total += 1.0;
        }
    }
    (win + tie / 2.0) / total
}

/// ランクベース（スート対称）のポケットペアレンジ。
fn pair_range(pairs: &[(Card, Card)], ranks: &[char]) -> Vec<f32> {
    let mut r = vec![0.0f32; pairs.len()];
    for (i, &(a, b)) in pairs.iter().enumerate() {
        if a.rank() == b.rank() && ranks.contains(&a.rank().to_char()) {
            r[i] = 1.0;
        }
    }
    r
}

#[test]
fn isomorphic_flops_have_equal_value() {
    // f2 は f1 の h<->s 像（スート同型）。スート対称レンジなら解は一致する
    // → ブループリントはカノニカルフロップだけ解けばよい（ロスレス）の根拠。
    let f1 = board3("2c 7d 9h");
    let f2 = board3("2c 7d 9s");

    // 同じカノニカル形へ写ること。
    let c1 = solver_core::iso::canonicalize(&f1);
    let c2 = solver_core::iso::canonicalize(&f2);
    assert_eq!(c1, c2, "f1, f2 must share a canonical flop");

    let p1 = FlopSpot::enumerate_combos(f1);
    let p2 = FlopSpot::enumerate_combos(f2);
    let v1 = FlopSpot::new(
        f1,
        10.0,
        100.0,
        pair_range(&p1, &['A', 'K', 'Q']),
        pair_range(&p1, &['J', 'T', '9']),
        no_bet(),
        no_bet(),
    )
    .solve(1)
    .game_value;
    let v2 = FlopSpot::new(
        f2,
        10.0,
        100.0,
        pair_range(&p2, &['A', 'K', 'Q']),
        pair_range(&p2, &['J', 'T', '9']),
        no_bet(),
        no_bet(),
    )
    .solve(1)
    .game_value;
    assert!(
        (v1 - v2).abs() < 1e-9,
        "isomorphic flops differ: {v1} vs {v2}"
    );
}

#[test]
fn forced_checkdown_equals_pot_times_equity() {
    let b = board3("2c 7d 9h");
    let pairs = FlopSpot::enumerate_combos(b);
    let hero = [card("Ah"), card("Ad")];
    let villain = [card("Kh"), card("Kd")];
    let r0 = range_from(&pairs, &[("Ah", "Ad")]);
    let r1 = range_from(&pairs, &[("Kh", "Kd")]);
    let pot = 10.0;
    let spot = FlopSpot::new(b, pot, 100.0, r0, r1, no_bet(), no_bet());
    let sol = spot.solve(1);

    let eq = two_card_equity(b, hero, villain);
    assert!(
        (sol.game_value - pot * eq).abs() < 1e-9,
        "value {} vs pot*equity {}",
        sol.game_value,
        pot * eq
    );
    assert!(sol.exploitability.abs() < 1e-9, "no decisions → 0 expl");
}

#[test]
#[ignore = "slow: 厳密 flop は約2万リバー部分木で重い。iso/bucketing 後に再評価"]
fn betting_flop_converges() {
    let b = board3("2c 7d 9h");
    let pairs = FlopSpot::enumerate_combos(b);
    let r0 = range_from(&pairs, &[("Ah", "Ad"), ("Kh", "Kd"), ("8c", "8d")]);
    let r1 = range_from(&pairs, &[("Ac", "Qs"), ("Th", "Td"), ("6h", "6d")]);
    let cfg = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = FlopSpot::new(b, 10.0, 100.0, r0, r1, cfg.clone(), cfg);
    let t0 = Instant::now();
    let sol = spot.solve(120);
    eprintln!(
        "flop betting: value={:.5} expl={:.6} ({:?})",
        sol.game_value,
        sol.exploitability,
        t0.elapsed()
    );
    assert!(
        sol.exploitability < 1e-2,
        "flop exploitability too high: {}",
        sol.exploitability
    );
}
