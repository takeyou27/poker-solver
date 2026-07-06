//! ブループリントの remap 正当性を軽量・決定的に検証する。
//!
//! ロスレス性は「均衡での同型」なので未収束の直接解とは数値が一致しない（収束前の加算順序差）。
//! 代わりに remap 機構そのものの正当性を検証する：
//! - 恒等 remap（カノニカル盤の lookup）は格納値と厳密一致
//! - 別スート盤の lookup は「カノニカル戦略行の置換」になっている（行の多重集合が一致）＝
//!   値を捏造/欠落せず、コンボを1:1で写しているだけ（＝ロスレス）

use solver_core::card::Card;
use solver_core::iso::canonical_with_perm;
use solver_core::{BetConfig, FlopBlueprint, FlopSpot, HuPreflop};
use std::str::FromStr;

fn board3(s: &str) -> [Card; 3] {
    let v: Vec<Card> = s.split_whitespace().map(|x| Card::from_str(x).unwrap()).collect();
    [v[0], v[1], v[2]]
}

#[test]
fn blueprint_remap_is_a_permutation() {
    let pf = HuPreflop::new(600, 1.0).solve(1200);

    // 非カノニカル盤（スート並びが最小でない）。
    let board = board3("Td 9h 2c");
    let (canon_cards, _perm) = canonical_with_perm(&board);
    let canon = [canon_cards[0], canon_cards[1], canon_cards[2]];
    assert_ne!(
        [board[0].index(), board[1].index(), board[2].index()],
        [canon[0].index(), canon[1].index(), canon[2].index()],
        "テスト盤はカノニカルと異なるべき（remap を実際に通すため）"
    );

    // カノニカル盤を1回だけ解いて格納（軽量のため少なめの反復）。
    let r_bb = FlopSpot::combo_range_from_classes(canon, &pf.bb_call);
    let r_sb = FlopSpot::combo_range_from_classes(canon, &pf.sb_open);
    let cfg = BetConfig {
        bet_fractions: vec![0.5],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: true,
    };
    let strat = FlopSpot::new(canon, 5.0, 97.5, r_bb, r_sb, cfg.clone(), cfg).solve_strategy_fast(24, None);
    let canon_strat: Vec<Vec<f32>> = strat
        .strategy
        .iter()
        .map(|row| row.iter().map(|&x| x as f32).collect())
        .collect();

    let mut bp = FlopBlueprint::new(strat.actions.clone(), canon_strat.len());
    bp.insert(canon, &canon_strat);

    // 1) 恒等 remap：カノニカル盤の lookup は格納値（量子化）に厳密一致。
    let id = bp.lookup(canon).expect("canon in blueprint");
    let mut id_max = 0.0f32;
    for (r, s) in id.iter().zip(&canon_strat) {
        for (a, b) in r.iter().zip(s) {
            id_max = id_max.max((a - b).abs());
        }
    }
    assert!(id_max < 1.5e-4, "identity remap should match quantized values: {id_max}");

    // 2) 別盤の lookup は各行が正規化され、かつ「カノニカル行の置換」である
    //    （行の多重集合が一致＝値を捏造/欠落せずコンボを写しているだけ）。
    let look = bp.lookup(board).expect("board maps to canon");
    assert_eq!(look.len(), canon_strat.len());
    for row in &look {
        let s: f32 = row.iter().sum();
        assert!((s - 1.0).abs() < 2e-3, "row not normalized: {s}");
    }
    let key = |rows: &[Vec<f32>]| -> Vec<Vec<i32>> {
        let mut v: Vec<Vec<i32>> = rows
            .iter()
            .map(|r| r.iter().map(|&x| (x * 10000.0).round() as i32).collect())
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        key(&look),
        key(&canon_strat),
        "remap は カノニカル戦略行の置換であるべき（ロスレス）"
    );
    eprintln!("[blueprint] remap OK: identity exact, permutation lossless");
}
