//! ベットサイズ・木構築で共有する型とロジック（river / turn 共通）。
//!
//! サイズはすべて相対（ポット比）で、絶対値は使わない。ベット/レイズはコール後
//! SPR≤閾値 なら all-in にスナップする（commit ルール）。

#![allow(clippy::cast_precision_loss)]

/// ベット木上のアクション（表示・解釈用ラベル）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Check,
    Call,
    Fold,
    /// このストリートで追加で入れる額（bb 等のチップ単位）。ベット/レイズ共通。
    Bet(f64),
}

/// ベット木の設定。
#[derive(Debug, Clone)]
pub struct BetConfig {
    /// 先手ベットのサイズ（現ポットに対する比）。
    pub bet_fractions: Vec<f64>,
    /// レイズのサイズ（コール後ポットに対する上乗せ比）。
    pub raise_fractions: Vec<f64>,
    /// commit 閾値。ベット/レイズ後（コールされた時）の SPR がこれ以下なら all-in にスナップ。
    pub commit_spr: f64,
    /// 常に all-in を選択肢に含めるか。
    pub allow_allin: bool,
}

impl Default for BetConfig {
    fn default() -> Self {
        Self {
            bet_fractions: vec![0.5, 1.0],
            raise_fractions: vec![1.0],
            commit_spr: 1.0,
            allow_allin: true,
        }
    }
}

/// 指定プレイヤーの street 拠出を `t` に設定した (c0, c1) を返す。
#[must_use]
pub(crate) fn set_contrib(c0: f64, c1: f64, player: usize, t: f64) -> (f64, f64) {
    if player == 0 { (t, c1) } else { (c0, t) }
}

/// 手番プレイヤーのベット/レイズ目標 street 拠出 `t` の一覧（昇順・重複なし）。
/// commit(SPR≤閾値) と all-in でスナップ・キャップする。`inv` は両者の現 street 拠出。
#[must_use]
pub(crate) fn bet_targets(
    bet: &BetConfig,
    pot: f64,
    stack: f64,
    player: usize,
    inv: [f64; 2],
    to_call: f64,
) -> Vec<f64> {
    let inv_opp = inv[1 - player];
    let pot_now = pot + inv[0] + inv[1];
    let first_in = to_call == 0.0;
    let pot_ref = if first_in { pot_now } else { pot_now + to_call };
    let fractions = if first_in {
        &bet.bet_fractions
    } else {
        &bet.raise_fractions
    };

    // ベット/レイズ後（コールされた時）の残スタックが SPR≤閾値 なら all-in にスナップ。
    let snap = |t: f64| -> f64 {
        let t = t.min(stack);
        let remaining = stack - t;
        let pot_if_called = pot + 2.0 * t;
        if remaining <= bet.commit_spr * pot_if_called {
            stack
        } else {
            t
        }
    };

    let mut targets: Vec<f64> = Vec::new();
    let mut push_target = |t: f64| {
        // 合法性: 相手拠出を真に上回り、最小レイズ（直前ベット額以上）を満たす。
        if t <= inv_opp + 1e-9 || t > stack + 1e-9 {
            return;
        }
        if !first_in && (t - inv_opp) < to_call - 1e-9 && (t - stack).abs() > 1e-9 {
            return; // 最小レイズ未満（all-in は例外）
        }
        if !targets.iter().any(|&x| (x - t).abs() < 1e-6) {
            targets.push(t);
        }
    };

    for &f in fractions {
        push_target(snap(inv_opp + f * pot_ref));
    }
    if bet.allow_allin {
        push_target(stack);
    }
    targets.sort_by(|a, b| a.partial_cmp(b).unwrap());
    targets
}
