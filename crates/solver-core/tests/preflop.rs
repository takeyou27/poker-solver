//! プリフロ・エンジン（HU プッシュ/フォールド）の検証。
//!
//! - exploitability が 0 へ収束（CFR エンジン＋エクイティ終端の正しさ）
//! - 既知の健全性：AA は常にジャム/コール、強いほどジャム率が高い
//! - スタック応答：短いほどワイドにジャム（Nash の性質）

use solver_core::{HuPreflop, PushFold, Rank, StartingHand};

#[test]
fn push_fold_converges_and_responds_to_stack() {
    // エクイティ行列はスタック非依存なので一度だけ構築。
    let spot = PushFold::new(2000);
    let short = spot.solve(8.0, 2500);
    let deep = spot.solve(16.0, 2500);

    let aa = short.index_of(StartingHand::pair(Rank::Ace)).unwrap();
    let kk = short.index_of(StartingHand::pair(Rank::King)).unwrap();
    let trash = short
        .index_of(StartingHand::offsuit(Rank::Seven, Rank::Two).unwrap())
        .unwrap();

    eprintln!(
        "8bb : value={:.4} expl={:.5} jam_freq={:.3} | AA jam={:.3} call={:.3}",
        short.game_value,
        short.exploitability,
        short.jam_frequency(),
        short.jam[aa],
        short.call[aa],
    );
    eprintln!(
        "16bb: value={:.4} expl={:.5} jam_freq={:.3} | 72o jam={:.3}",
        deep.game_value,
        deep.exploitability,
        deep.jam_frequency(),
        deep.jam[trash],
    );

    // 収束（エンジンの正しさ）。
    assert!(
        short.exploitability < 0.02,
        "8bb expl: {}",
        short.exploitability
    );
    assert!(
        deep.exploitability < 0.02,
        "16bb expl: {}",
        deep.exploitability
    );
    // AA は常にジャム＆コール。
    assert!(short.jam[aa] > 0.99 && short.call[aa] > 0.95);
    // 強いほどジャム/コール率が高い。
    assert!(short.jam[aa] >= short.jam[trash]);
    assert!(short.call[aa] >= short.call[kk] && short.call[kk] >= short.call[trash]);
    // スタック応答：短い方がワイドにジャム。
    assert!(
        short.jam_frequency() > deep.jam_frequency(),
        "shorter stack must jam wider: 8bb={} 16bb={}",
        short.jam_frequency(),
        deep.jam_frequency()
    );
    // 8bb はかなりワイド。
    assert!(
        short.jam_frequency() > 0.6,
        "8bb jam freq: {}",
        short.jam_frequency()
    );
}

#[test]
fn hu_preflop_tree_converges_and_is_sane() {
    // 100bb HU フルツリー。SeeFlop は暫定リーフ（エクイティ実現 R=1.0＝走り切り）。
    let spot = HuPreflop::new(2000, 1.0);
    let sol = spot.solve(3000);

    let aa = sol.index_of(StartingHand::pair(Rank::Ace)).unwrap();
    let trash = sol
        .index_of(StartingHand::offsuit(Rank::Seven, Rank::Two).unwrap())
        .unwrap();

    eprintln!(
        "HU preflop: value={:.4}bb expl={:.5}bb open_freq={:.3} | AA open={:.3} limp={:.3} 3bet={:.3} call={:.3} | 72o open={:.3}",
        sol.game_value,
        sol.exploitability,
        sol.open_frequency(),
        sol.sb_open[aa],
        sol.sb_limp[aa],
        sol.bb_3bet[aa],
        sol.bb_call[aa],
        sol.sb_open[trash],
    );

    // 収束（エンジン＋ツリー＋差し替え可能終端が正しい）。
    assert!(
        sol.exploitability < 0.05,
        "expl too high: {}",
        sol.exploitability
    );
    // AA は降りない（open か limp で必ず参加）。limp 枝追加で open 100% ではなくなる。
    assert!(
        sol.sb_open[aa] + sol.sb_limp[aa] > 0.95,
        "AA must play: open={} limp={}",
        sol.sb_open[aa],
        sol.sb_limp[aa]
    );
    assert!(
        sol.bb_3bet[aa] > 0.5,
        "AA should 3bet a lot: {}",
        sol.bb_3bet[aa]
    );
    // SB/BB の各アクション確率は正規化されている（合計 ≤ 1）。
    assert!(sol.sb_open[aa] + sol.sb_limp[aa] <= 1.0 + 1e-6);
    assert!(sol.bb_call[aa] + sol.bb_3bet[aa] <= 1.0 + 1e-6);
    // 弱ハンドは AA より参加しにくい（健全性）。
    assert!(sol.sb_open[aa] + sol.sb_limp[aa] >= sol.sb_open[trash] + sol.sb_limp[trash]);
    // 参加頻度（open+limp）は妥当な範囲。
    let f = sol.open_frequency();
    assert!((0.0..=1.0).contains(&f), "open freq: {f}");
}
