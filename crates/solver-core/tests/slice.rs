//! 縦スライス検証：プリフロ（SB open → BB call）→ フロップ。
//!
//! プリフロ解からレンジを伝播し、指定フロップを解いてルート（OOP=BB 先手）戦略を取り出す
//! 一連の配線（`combo_range_from_classes` / `solve_strategy`）を検証する。

use solver_core::card::Card;
use solver_core::{BetConfig, FlopSpot, HuPreflop};
use std::str::FromStr;

fn board3(s: &str) -> [Card; 3] {
    let v: Vec<Card> = s.split_whitespace().map(|x| Card::from_str(x).unwrap()).collect();
    [v[0], v[1], v[2]]
}

fn no_bet() -> BetConfig {
    BetConfig {
        bet_fractions: vec![],
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    }
}

/// SRP（open→call）のレンジを board に伝播し、強制チェックダウンで配線を検証する。
#[test]
fn open_call_flop_checkdown_plumbing() {
    // プリフロを解いて open / call レンジを得る。
    let pf = HuPreflop::new(500, 1.0).solve(1500);
    let board = board3("Jh Ts 9c");

    // OOP=BB(call)、IP=SB(open)。クラス頻度はそのまま StartingHand::all() 順。
    let r_bb = FlopSpot::combo_range_from_classes(board, &pf.bb_call);
    let r_sb = FlopSpot::combo_range_from_classes(board, &pf.sb_open);

    // 伝播されたレンジに質量がある（call/open とも非空）。
    assert!(r_bb.iter().sum::<f32>() > 0.0, "BB call range empty");
    assert!(r_sb.iter().sum::<f32>() > 0.0, "SB open range empty");
    // ボード上のカードを含むコンボは 0。
    let combos = FlopSpot::enumerate_combos(board);
    assert_eq!(combos.len(), r_bb.len());

    let spot = FlopSpot::new(board, 5.0, 97.5, r_bb, r_sb, no_bet(), no_bet());
    let sol = spot.solve_strategy(1);

    // 強制チェックダウンなのでルートのアクションは Check のみ。
    assert_eq!(sol.actions, vec!["Check".to_string()]);
    // 各コンボの戦略は正規化（合計≈1）。
    for row in &sol.strategy {
        let s: f64 = row.iter().sum();
        assert!((s - 1.0).abs() < 1e-6, "row not normalized: {s}");
    }
    // 決定が無いので exploitability ≈ 0。
    assert!(sol.exploitability.abs() < 1e-6, "expl={}", sol.exploitability);
    assert!(sol.game_value.is_finite());
    eprintln!(
        "[checkdown] combos={} value={:.4} expl={:.6}",
        combos.len(),
        sol.game_value,
        sol.exploitability
    );
}

/// ベットを含むフロップ解の所要時間を計測（既定では無視）。明示実行で確認。
#[test]
#[ignore = "重い（フルレンジのフロップ解）。明示実行で計測"]
fn open_call_flop_timing() {
    use std::time::Instant;
    let pf = HuPreflop::new(500, 1.0).solve(1500);
    let board = board3("Jh Ts 9c");
    let r_bb = FlopSpot::combo_range_from_classes(board, &pf.bb_call);
    let r_sb = FlopSpot::combo_range_from_classes(board, &pf.sb_open);

    // ベット 50% のみ＋all-in（木を小さく）。
    let cfg = BetConfig {
        bet_fractions: vec![0.5],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: true,
    };
    let t0 = Instant::now();
    let spot = FlopSpot::new(board, 5.0, 97.5, r_bb, r_sb, cfg.clone(), cfg);
    eprintln!("[timing] build FlopSpot: {:?}", t0.elapsed());

    let t1 = Instant::now();
    let sol = spot.solve_strategy(5);
    let per = t1.elapsed().as_secs_f64() / 5.0;
    eprintln!(
        "[timing] solve 5 iters: {:?}  (~{:.2}s/iter → 80iter≈{:.0}s)  expl={:.4}",
        t1.elapsed(),
        per,
        per * 80.0,
        sol.exploitability
    );
    assert!(sol.actions.len() > 1);
}
