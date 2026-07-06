//! vectorized CFR の共有部品（river / turn / flop で共通）。
//!
//! 各ストリートのソルバーは「ベット木の構築」と「チャンス層の有無」が異なるが、
//! 1決定ノードの累積量（[`Accum`]）と終端/集計のヘルパーは共通なのでここに集約する。
//! CFR 再帰本体（`cfr` / `eval_avg` / `br_cfv`）は各ソルバーに残している（将来の汎用エンジン化候補）。

#![allow(clippy::cast_precision_loss)]

/// DCFR（Discounted CFR）の反復ごとの割引係数。
/// 正の累積 regret を `pos`、負を `neg` で割引し、累積戦略を `strat` で割引してから加算する。
/// 既定 α=1.5, β=0, γ=2（Brown & Sandholm 2019）。β=0 → neg=0.5 固定。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Discount {
    pub pos: f64,
    pub neg: f64,
    pub strat: f64,
}

impl Discount {
    pub fn dcfr(t: usize) -> Self {
        let t = t as f64;
        let ta = t.powf(1.5);
        Self {
            pos: ta / (ta + 1.0),
            neg: 0.5,
            strat: (t / (t + 1.0)).powi(2),
        }
    }
}

/// 1決定ノードの累積 regret・累積戦略（コンボ×アクションの平坦配列）。
/// 省メモリのため **f32 ストレージ**（CFV 計算は f64、更新時に f64→f32 へキャスト）。
#[derive(Debug)]
pub(crate) struct Accum {
    pub regret: Vec<f32>,
    pub strategy_sum: Vec<f32>,
    pub nact: usize,
}

impl Accum {
    pub fn new(n_combos: usize, nact: usize) -> Self {
        Self {
            regret: vec![0.0; n_combos * nact],
            strategy_sum: vec![0.0; n_combos * nact],
            nact,
        }
    }

    /// 現在の戦略（コンボ行ごとに正の regret を正規化、なければ一様）。
    pub fn current_strategy(&self, n: usize) -> Vec<f64> {
        normalize_rows(&self.regret, n, self.nact, true)
    }

    /// 平均戦略（累積戦略を正規化、なければ一様）。
    pub fn average_strategy(&self, n: usize) -> Vec<f64> {
        normalize_rows(&self.strategy_sum, n, self.nact, false)
    }
}

/// 行（コンボ）ごとに正規化。`floor_positive` のとき負値を0で下限クランプ（regret matching）。
/// 入力は f32 ストレージ、出力は f64（戦略は f64 で扱う）。
fn normalize_rows(src: &[f32], n: usize, nact: usize, floor_positive: bool) -> Vec<f64> {
    let mut s = vec![0.0; n * nact];
    normalize_rows_into(&mut s, src, n, nact, floor_positive);
    s
}

/// [`normalize_rows`] の割当てなし版（`s` 長は `n*nact`）。
fn normalize_rows_into(s: &mut [f64], src: &[f32], n: usize, nact: usize, floor_positive: bool) {
    for c in 0..n {
        let base = c * nact;
        let row = &src[base..base + nact];
        let sum: f64 = if floor_positive {
            row.iter().map(|&r| f64::from(r).max(0.0)).sum()
        } else {
            row.iter().map(|&r| f64::from(r)).sum()
        };
        if sum > 0.0 {
            for a in 0..nact {
                let v = if floor_positive {
                    f64::from(row[a]).max(0.0)
                } else {
                    f64::from(row[a])
                };
                s[base + a] = v / sum;
            }
        } else {
            for a in 0..nact {
                s[base + a] = 1.0 / nact as f64;
            }
        }
    }
}

/// アクティブコンボに対する Σ range[i]*cfv[i]。
pub(crate) fn weighted_sum(range: &[f64], cfv: &[f64], active: &[usize]) -> f64 {
    active.iter().map(|&i| range[i] * cfv[i]).sum()
}

/// フォールド終端の利得（`player` 視点）。`pot` は事前ポット、`c0`/`c1` は street 拠出。
pub(crate) fn fold_payoff(pot: f64, player: usize, folder: usize, c0: f64, c1: f64) -> f64 {
    if folder == player {
        if player == 0 { -c0 } else { -c1 }
    } else if player == 0 {
        pot + c1
    } else {
        pot + c0
    }
}

/// スライス中の最大値のインデックス。
pub(crate) fn argmax(s: &[f64]) -> usize {
    let mut best = 0;
    for (i, &v) in s.iter().enumerate() {
        if v > s[best] {
            best = i;
        }
    }
    best
}
