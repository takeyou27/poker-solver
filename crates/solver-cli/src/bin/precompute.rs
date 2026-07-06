//! フロップ・ブループリント事前計算ツール（SRP / 3betポット / 4betポット）。
//!
//! 各局面でカノニカル 1,755 フロップを Check / Bet 50% / Bet 100% で解き、BB のフロップ
//! ルート戦略を `flop_<scenario>.bin` に保存。5bet はプリフロ all-in なので対象外。
//!
//! 使い方:
//!   cargo run --release --bin precompute               # 全局面・全フロップ（再開可）
//!   cargo run --release --bin precompute -- 3bet       # 3betポットのみ
//!   cargo run --release --bin precompute -- all 50     # 全局面・先頭50フロップ
//!   cargo run --release --bin precompute -- srp 50 96  # SRP・先頭50・96反復
//!   cargo run --release --bin precompute -- srp 0 64 96 # SRP・全部・64反復・96バケット
//!
//! 高速化: 強度バケッティング（mean-field 近似）で 1176 コンボ→`BUCKETS_DEFAULT` クラスタに
//! 集約して解く。厳密比 ~50倍・確信反転0%（混合比はわずかにずれる）。4番目の引数で調整可。

#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::time::Instant;

use solver_core::iso::canonical_flops;
use solver_core::{BetConfig, FlopBlueprint, FlopSpot, HuPreflop, HuPreflopSolution};

const SAMPLES: usize = 2000;
const PRE_ITERS: usize = 3000;
const FLOP_ITERS_DEFAULT: usize = 64;
/// 強度バケット数（mean-field 近似・速度/精度のつまみ）。実測で **k=12 で頻度誤差L1が完全収束**
/// （k≥12 は精度ゲインゼロ）・確信反転はkに不変。テクスチャ差の安全マージンで既定16（厳密比 ~110倍）。
const BUCKETS_DEFAULT: usize = 16;
const CHECKPOINT: usize = 25;
const SCENARIOS: [&str; 3] = ["srp", "3bet", "4bet"];

fn out_path(scenario: &str) -> String {
    format!("flop_{scenario}.bin")
}

fn save(bp: &FlopBlueprint, scenario: &str) {
    let path = out_path(scenario);
    let tmp = format!("{path}.tmp");
    {
        let mut w = BufWriter::new(File::create(&tmp).expect("create tmp blueprint"));
        bp.write(&mut w).expect("write blueprint");
    }
    std::fs::rename(&tmp, &path).expect("rename blueprint");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let scenario_arg = args.get(1).map_or("all", |s| s.as_str());
    // limit: 先頭 N フロップ（0 または未指定で全部）。
    let limit = args
        .get(2)
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&l| l > 0);
    let iters = args
        .get(3)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(FLOP_ITERS_DEFAULT);
    let buckets = args
        .get(4)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(BUCKETS_DEFAULT);

    let scenarios: Vec<&str> = if scenario_arg == "all" {
        SCENARIOS.to_vec()
    } else {
        vec![scenario_arg]
    };

    eprintln!("[precompute] building equity + solving preflop (~20s)...");
    let pre = HuPreflop::new(SAMPLES, 1.0).solve(PRE_ITERS);

    for scn in scenarios {
        solve_scenario(&pre, scn, limit, iters, buckets);
    }
}

fn solve_scenario(
    pre: &HuPreflopSolution,
    scenario: &str,
    limit: Option<usize>,
    iters: usize,
    buckets: usize,
) {
    let Some((pot, stack, oop, ip)) = pre.postflop_scenario(scenario) else {
        eprintln!("[precompute] unknown scenario: {scenario}");
        return;
    };

    let flops = canonical_flops();
    let total = limit.map_or(flops.len(), |l| l.min(flops.len()));

    // 既存ブループリントから再開。
    let mut bp = match File::open(out_path(scenario)) {
        Ok(f) => FlopBlueprint::read(&mut BufReader::new(f)).ok(),
        Err(_) => None,
    };
    if let Some(b) = &bp {
        eprintln!("[precompute][{scenario}] resuming: {} flops done", b.len());
    }
    eprintln!(
        "[precompute][{scenario}] pot={pot} stack={stack} target {total} flops @ {iters} iters, {buckets} buckets (Check/Bet50%/Bet100%)"
    );

    // フロップは Check/Bet50%/Bet100%、ターン/リバーは1サイズ(75%)で木を抑制。
    // レイズはポット大の1サイズ。SPR≤1 で commit→all-in（深くなったら自動オールイン）。
    // フロップ Check/Bet50%/Bet100%＋レイズ。ターン/リバー bet 75%＋レイズ（ポット大1サイズ）。
    let cfg_flop = || BetConfig {
        bet_fractions: vec![0.5, 1.0],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };
    let cfg_later = || BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: false,
    };

    let t0 = Instant::now();
    let mut solved = 0usize;
    for (i, &flop) in flops.iter().take(total).enumerate() {
        if bp.as_ref().is_some_and(|b| b.contains(flop)) {
            continue;
        }
        let tf = Instant::now();
        let r_oop = FlopSpot::combo_range_from_classes(flop, &oop);
        let r_ip = FlopSpot::combo_range_from_classes(flop, &ip);
        let spot = FlopSpot::new(flop, pot, stack, r_oop, r_ip, cfg_flop(), cfg_later());
        let strat = spot.solve_strategy_bucketed(iters, buckets, None);

        let strategy_f32: Vec<Vec<f32>> = strat
            .strategy
            .iter()
            .map(|row| row.iter().map(|&x| x as f32).collect())
            .collect();
        let bpref =
            bp.get_or_insert_with(|| FlopBlueprint::new(strat.actions.clone(), strat.strategy.len()));
        bpref.insert(flop, &strategy_f32);
        solved += 1;

        let el = t0.elapsed().as_secs_f64();
        let rate = solved as f64 / el;
        let remaining = (total - (i + 1)) as f64;
        eprintln!(
            "[precompute][{scenario}] {:>4}/{total}  {}{}{}  {:.0}s/flop  done={}  ETA {:.1}h",
            i + 1,
            flop[0],
            flop[1],
            flop[2],
            tf.elapsed().as_secs_f64(),
            bpref.len(),
            remaining / rate.max(1e-9) / 3600.0
        );
        if solved % CHECKPOINT == 0 {
            save(bpref, scenario);
        }
    }

    if let Some(bp) = &bp {
        save(bp, scenario);
        eprintln!(
            "[precompute][{scenario}] DONE: {} flops (+{solved} this run, {:.0}s)",
            bp.len(),
            t0.elapsed().as_secs_f64()
        );
    }
}
