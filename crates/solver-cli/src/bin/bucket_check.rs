//! 実レンジ（SRP）でバケット版 vs 厳密版のアクション一致率・速度を検証（1回・明示実行）。
//!   cargo run --release --bin bucket_check

#![allow(clippy::cast_precision_loss)]

use std::time::Instant;

use solver_core::card::Card;
use solver_core::{BetConfig, FlopSpot, HuPreflop};
use std::str::FromStr;

fn argmax(row: &[f64]) -> (usize, f64) {
    let mut bi = 0;
    let mut bv = row[0];
    for (a, &v) in row.iter().enumerate() {
        if v > bv {
            bv = v;
            bi = a;
        }
    }
    (bi, bv)
}

fn main() {
    let board = [
        Card::from_str("Jh").unwrap(),
        Card::from_str("Ts").unwrap(),
        Card::from_str("9c").unwrap(),
    ];
    eprintln!("[bucket_check] solving preflop (~20s)...");
    let pre = HuPreflop::new(2000, 1.0).solve(3000);
    let (pot, stack, oop, ip) = pre.postflop_scenario("srp").unwrap();
    let r0 = FlopSpot::combo_range_from_classes(board, &oop);
    let r1 = FlopSpot::combo_range_from_classes(board, &ip);
    let n = r0.len();

    let cfg_flop = BetConfig {
        bet_fractions: vec![0.5, 1.0],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let cfg_later = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let spot = FlopSpot::new(board, pot, stack, r0.clone(), r1.clone(), cfg_flop, cfg_later);
    let iters = 64usize;

    let t = Instant::now();
    let ex = spot.solve_strategy_fast(iters, None);
    let t_ex = t.elapsed().as_secs_f64();
    let nact = ex.actions.len();
    eprintln!("[exact] {iters} iters: {t_ex:.1}s, actions={:?}", ex.actions);

    // OOP のレンジ内コンボのみで評価（到達>0）。
    let active: Vec<usize> = (0..n).filter(|&c| r0[c] > 0.0).collect();
    for k in [4usize, 8, 12, 16, 20, 24] {
        let t = Instant::now();
        let bu = spot.solve_strategy_bucketed(iters, k, None);
        let t_bu = t.elapsed().as_secs_f64();
        let mut ng = 0usize;
        let mut l1 = 0.0f64;
        for &c in &active {
            let (ei, ev) = argmax(&ex.strategy[c]);
            let (bi, bv) = argmax(&bu.strategy[c]);
            for a in 0..nact {
                l1 += (ex.strategy[c][a] - bu.strategy[c][a]).abs();
            }
            if ev > 0.7 && bi != ei && bv > 0.5 {
                ng += 1;
            }
        }
        let m = active.len();
        eprintln!(
            "[bucket k={k:>3}] {t_bu:.2}s ({:.1}x)  NG={ng}/{m} ({:.2}%)  L1/combo={:.3}",
            t_ex / t_bu,
            100.0 * ng as f64 / m as f64,
            l1 / m as f64
        );
    }
}
