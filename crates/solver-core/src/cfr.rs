//! CFR（Counterfactual Regret Minimization）コア。
//!
//! まずは正しさ優先の **vanilla CFR**（全ツリー走査・同時更新・一様平均）を実装する。
//! Kuhn ポーカーで収束（exploitability → 0）を確認できる土台。
//! CFR+/DCFR（正則化・線形平均・交互更新）は同じ regret-matching 層への
//! 差し替えとして後段で載せる。
//!
//! ゲームは [`Game`] トレイトで抽象化し、チャンスノード（カード配布・ボード）を
//! 含む2人ゼロサム展開形ゲームを表現する。利得はすべて **プレイヤー0視点** で扱う。

// ソルバーは数値計算が主体で usize→f64 等の変換が頻出する。値域は十分小さく
// 精度劣化は実害がないため、このモジュールに限り該当 lint を許可する。
#![allow(clippy::cast_precision_loss)]

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// CFR が解く2人ゼロサム展開形ゲーム。
///
/// 状態は不変な値として扱い、子状態は都度生成する（小〜中規模ツリー前提）。
/// 同一インフォセットに属する状態では [`Game::actions`] の並び順が一致している必要がある
/// （regret のインデックス整合のため）。
pub trait Game {
    /// ゲーム状態（ノード）。
    type State: Clone;
    /// インフォセットのキー。手番プレイヤーの私的情報＋公開履歴で一意化する。
    type Infoset: Clone + Eq + Hash;

    /// 初期状態（通常はカード配布のチャンスノード）。
    fn root(&self) -> Self::State;

    /// 終端ノードか。
    fn is_terminal(&self, state: &Self::State) -> bool;

    /// 終端利得（プレイヤー0視点）。
    fn utility(&self, state: &Self::State) -> f64;

    /// チャンスノードか。
    fn is_chance(&self, state: &Self::State) -> bool;

    /// チャンスノードの (子状態, 確率) 一覧。確率の総和は 1。
    fn chance_outcomes(&self, state: &Self::State) -> Vec<(Self::State, f64)>;

    /// 決定ノードの手番プレイヤー（0 または 1）。
    fn current_player(&self, state: &Self::State) -> usize;

    /// 手番プレイヤーのインフォセットキー。
    fn infoset_key(&self, state: &Self::State) -> Self::Infoset;

    /// 各合法アクションに対応する子状態（固定順）。
    fn actions(&self, state: &Self::State) -> Vec<Self::State>;
}

/// 1インフォセットの累積 regret と累積戦略。
#[derive(Debug, Clone)]
struct InfoNode {
    regret_sum: Vec<f64>,
    strategy_sum: Vec<f64>,
}

impl InfoNode {
    fn new(actions: usize) -> Self {
        Self {
            regret_sum: vec![0.0; actions],
            strategy_sum: vec![0.0; actions],
        }
    }

    /// 現在の戦略（正の regret に比例。なければ一様）。
    fn current_strategy(&self) -> Vec<f64> {
        let positive: Vec<f64> = self.regret_sum.iter().map(|r| r.max(0.0)).collect();
        normalize(&positive)
    }

    /// 平均戦略（累積戦略を正規化。なければ一様）。
    fn average_strategy(&self) -> Vec<f64> {
        normalize(&self.strategy_sum)
    }
}

/// 非負ベクトルを確率分布に正規化する。総和 0 なら一様分布。
fn normalize(weights: &[f64]) -> Vec<f64> {
    let sum: f64 = weights.iter().sum();
    if sum > 0.0 {
        weights.iter().map(|w| w / sum).collect()
    } else {
        let n = weights.len();
        vec![1.0 / n as f64; n]
    }
}

/// CFR ソルバー。インフォセットごとの累積量を保持する。
pub struct Solver<G: Game> {
    nodes: HashMap<G::Infoset, InfoNode>,
}

impl<G: Game> std::fmt::Debug for Solver<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Solver")
            .field("infosets", &self.nodes.len())
            .finish()
    }
}

impl<G: Game> Default for Solver<G> {
    fn default() -> Self {
        Self {
            nodes: HashMap::new(),
        }
    }
}

impl<G: Game> Solver<G> {
    /// 空のソルバーを作る。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 学習したインフォセット数。
    #[must_use]
    pub fn infoset_count(&self) -> usize {
        self.nodes.len()
    }

    /// 指定回数だけ CFR 反復を回す（全ツリー走査・同時更新）。
    pub fn train(&mut self, game: &G, iterations: usize) {
        let root = game.root();
        for _ in 0..iterations {
            self.cfr(game, &root, [1.0, 1.0], 1.0);
        }
    }

    /// CFR 再帰。戻り値はこの部分木のプレイヤー0視点の期待利得。
    ///
    /// `reach_p` は各プレイヤーの戦略到達確率、`reach_c` はチャンス到達確率。
    fn cfr(&mut self, game: &G, state: &G::State, reach_p: [f64; 2], reach_c: f64) -> f64 {
        if game.is_terminal(state) {
            return game.utility(state);
        }
        if game.is_chance(state) {
            let mut util = 0.0;
            for (child, prob) in game.chance_outcomes(state) {
                util += prob * self.cfr(game, &child, reach_p, reach_c * prob);
            }
            return util;
        }

        let player = game.current_player(state);
        let key = game.infoset_key(state);
        let children = game.actions(state);
        let n = children.len();

        let strategy = self
            .nodes
            .entry(key.clone())
            .or_insert_with(|| InfoNode::new(n))
            .current_strategy();

        // 各アクションの子価値（プレイヤー0視点）とノード価値を求める。
        let mut child_util = vec![0.0; n];
        let mut node_util = 0.0;
        for a in 0..n {
            let mut next = reach_p;
            next[player] *= strategy[a];
            child_util[a] = self.cfr(game, &children[a], next, reach_c);
            node_util += strategy[a] * child_util[a];
        }

        // 反実仮想到達確率＝相手の戦略到達 × チャンス到達。
        let cf_reach = reach_p[1 - player] * reach_c;
        // 手番プレイヤー視点へ符号を合わせる（プレイヤー1は -利得）。
        let sign = if player == 0 { 1.0 } else { -1.0 };

        let node = self.nodes.get_mut(&key).expect("inserted above");
        for a in 0..n {
            let regret = sign * (child_util[a] - node_util);
            node.regret_sum[a] += cf_reach * regret;
            node.strategy_sum[a] += reach_p[player] * strategy[a];
        }

        node_util
    }

    /// 指定インフォセットの平均戦略（学習済みなら）。
    #[must_use]
    pub fn average_strategy(&self, key: &G::Infoset) -> Option<Vec<f64>> {
        self.nodes.get(key).map(InfoNode::average_strategy)
    }

    /// 平均戦略同士の自己対戦による期待利得（プレイヤー0視点）。
    #[must_use]
    pub fn expected_value(&self, game: &G) -> f64 {
        self.ev_average(game, &game.root())
    }

    fn ev_average(&self, game: &G, state: &G::State) -> f64 {
        if game.is_terminal(state) {
            return game.utility(state);
        }
        if game.is_chance(state) {
            return game
                .chance_outcomes(state)
                .into_iter()
                .map(|(child, prob)| prob * self.ev_average(game, &child))
                .sum();
        }
        let key = game.infoset_key(state);
        let children = game.actions(state);
        let strategy = self
            .average_strategy(&key)
            .unwrap_or_else(|| vec![1.0 / children.len() as f64; children.len()]);
        children
            .iter()
            .zip(strategy)
            .map(|(child, p)| p * self.ev_average(game, child))
            .sum()
    }

    /// 平均戦略プロファイルの exploitability（厳密値）。
    ///
    /// **総当たりで純粋最適応答を計算する実装で、インフォセット数に対して指数的**。
    /// Kuhn のような小ゲームの検証用途に限る（実ソルバーのスケーラブルな
    /// 最適応答計算は後段で別途実装する）。0 に近づくほど均衡に近い。
    #[must_use]
    pub fn exploitability_brute_force(&self, game: &G) -> f64 {
        let value = self.expected_value(game);
        // プレイヤー0は利得最大化、プレイヤー1は（プレイヤー0視点利得の）最小化。
        let br0 = self.best_response_value(game, 0);
        let br1_for_p0 = self.best_response_value(game, 1);
        let gain0 = br0 - value;
        let gain1 = value - br1_for_p0;
        f64::midpoint(gain0, gain1)
    }

    /// プレイヤー `br_player` が（相手は平均戦略のまま）純粋戦略で最適応答した
    /// ときの、プレイヤー0視点の期待利得。総当たり。
    fn best_response_value(&self, game: &G, br_player: usize) -> f64 {
        let mut infosets = Vec::new();
        let mut seen = HashSet::new();
        Self::collect_infosets(game, &game.root(), br_player, &mut infosets, &mut seen);

        let total: usize = infosets.iter().map(|(_, n)| *n).product();
        let mut best = if br_player == 0 {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        for combo in 0..total {
            let mut assign = HashMap::new();
            let mut rem = combo;
            for (key, n) in &infosets {
                assign.insert(key.clone(), rem % n);
                rem /= n;
            }
            let v = self.ev_with_pure(game, &game.root(), br_player, &assign);
            best = if br_player == 0 {
                best.max(v)
            } else {
                best.min(v)
            };
        }
        best
    }

    /// `br_player` のインフォセット (key, アクション数) を重複なく収集する。
    fn collect_infosets(
        game: &G,
        state: &G::State,
        br_player: usize,
        out: &mut Vec<(G::Infoset, usize)>,
        seen: &mut HashSet<G::Infoset>,
    ) {
        if game.is_terminal(state) {
            return;
        }
        if game.is_chance(state) {
            for (child, _) in game.chance_outcomes(state) {
                Self::collect_infosets(game, &child, br_player, out, seen);
            }
            return;
        }
        let children = game.actions(state);
        if game.current_player(state) == br_player {
            let key = game.infoset_key(state);
            if seen.insert(key.clone()) {
                out.push((key, children.len()));
            }
        }
        for child in &children {
            Self::collect_infosets(game, child, br_player, out, seen);
        }
    }

    /// `br_player` が割当 `assign`（インフォセット→アクション）の純粋戦略、
    /// 相手が平均戦略、チャンスが確率分布のときのプレイヤー0視点期待利得。
    fn ev_with_pure(
        &self,
        game: &G,
        state: &G::State,
        br_player: usize,
        assign: &HashMap<G::Infoset, usize>,
    ) -> f64 {
        if game.is_terminal(state) {
            return game.utility(state);
        }
        if game.is_chance(state) {
            return game
                .chance_outcomes(state)
                .into_iter()
                .map(|(child, prob)| prob * self.ev_with_pure(game, &child, br_player, assign))
                .sum();
        }
        let key = game.infoset_key(state);
        let children = game.actions(state);
        if game.current_player(state) == br_player {
            let a = assign[&key];
            self.ev_with_pure(game, &children[a], br_player, assign)
        } else {
            let strategy = self
                .average_strategy(&key)
                .unwrap_or_else(|| vec![1.0 / children.len() as f64; children.len()]);
            children
                .iter()
                .zip(strategy)
                .map(|(child, p)| p * self.ev_with_pure(game, child, br_player, assign))
                .sum()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_uniform_when_zero() {
        assert_eq!(normalize(&[0.0, 0.0]), vec![0.5, 0.5]);
    }

    #[test]
    fn normalize_proportional() {
        assert_eq!(normalize(&[1.0, 3.0]), vec![0.25, 0.75]);
    }

    #[test]
    fn current_strategy_floors_negative_regret() {
        let node = InfoNode {
            regret_sum: vec![-2.0, 4.0],
            strategy_sum: vec![0.0, 0.0],
        };
        assert_eq!(node.current_strategy(), vec![0.0, 1.0]);
    }
}
