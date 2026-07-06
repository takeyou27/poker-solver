//! river サブゲームソルバー（レンジ対レンジの vectorized CFR）。
//!
//! 固定5枚ボード上で、両者のレンジ（コンボ重みベクトル・カード除去）を入力に、
//! ベット木を vectorized CFR で解く。infoset ごとにコンボ全体の戦略・regret を
//! ベクトルで保持し、相手レンジとの（カード除去つき）内積で反実仮想値を一括計算する。
//!
//! 本ストリート（river）はチャンスノードを持たない。ターン/フロップ拡張時は
//! チャンス（ボードカード配布）を上に重ねる。
//!
//! ベット木：OOP 先手 → check / bet（複数サイズ）。ベットに対しては fold / call / raise。
//! サイズは [`BetConfig`] で相対指定し、コール後 SPR≤閾値 のベット/レイズは all-in にスナップ
//! （commit ルール）。アルゴリズムは alternating CFR+（regret 正則化＋線形平均）。
//!
//! 利得は「river 開始からのプレイヤー0の純チップ変動」（定和：u0+u1 = 開始ポット）。
//! exploitability は均衡値からの逸脱で測るため定和定数は影響しない。

// コンボ数・確率の f64 変換が頻出。値域は十分小さく精度劣化は無害なため許可。
#![allow(clippy::cast_precision_loss)]
// w/l/tie や a/b/c など数式・カードの1文字名が自然なドメインのため許可。
#![allow(clippy::many_single_char_names)]

use crate::betting::{Action, BetConfig, bet_targets, set_contrib};
use crate::bucket::{buckets_used, strength_buckets};
use crate::card::Card;
use crate::eval::evaluate;
use crate::vcfr::{Accum, Discount, argmax, fold_payoff, weighted_sum};

/// 1つのコンボ（2枚）。`mask` は2枚のカードビット（カード除去判定用）。
#[derive(Debug, Clone, Copy)]
struct Combo {
    cards: [Card; 2],
    mask: u64,
}

/// ベット木のノード。
#[derive(Debug)]
enum Node {
    /// ショーダウン終端。`c0`/`c1` は各プレイヤーの river 拠出額。
    Showdown { c0: f64, c1: f64 },
    /// フォールド終端。`folder` が降りた。
    Fold { folder: usize, c0: f64, c1: f64 },
    /// 決定ノード。
    Decision {
        player: usize,
        actions: Vec<Action>,
        children: Vec<usize>,
    },
}

/// river サブゲームの設定。
#[derive(Debug)]
pub struct RiverSpot {
    pot: f64,
    stack: f64,
    combos: Vec<Combo>,
    /// コンボごとの2枚のカードインデックス（0..52、ショーダウン集計用）。
    ci: Vec<[usize; 2]>,
    strength: Vec<u32>,
    /// 役の強さ昇順に並べたコンボインデックス（O(n) ショーダウン用、構築時に1回）。
    sorted: Vec<usize>,
    range0: Vec<f64>,
    range1: Vec<f64>,
    active0: Vec<usize>,
    active1: Vec<usize>,
    bet: BetConfig,
    n: usize,
}

/// 解の結果（平均戦略・ゲーム価値・exploitability）。
#[derive(Debug)]
pub struct RiverSolution {
    root: usize,
    nodes: Vec<Node>,
    avg: Vec<Vec<f64>>,
    n: usize,
    /// プレイヤー0の期待利得（チップ、配札確率で正規化）。
    pub game_value: f64,
    /// 平均戦略プロファイルの exploitability。
    pub exploitability: f64,
}

impl RiverSolution {
    /// ルート（OOP 先手）ノード id。
    #[must_use]
    pub fn root(&self) -> usize {
        self.root
    }

    /// 指定決定ノードの平均戦略（コンボ×アクションの平坦配列）。終端は `None`。
    #[must_use]
    pub fn strategy(&self, node: usize) -> Option<&[f64]> {
        match self.nodes.get(node) {
            Some(Node::Decision { .. }) => Some(&self.avg[node]),
            _ => None,
        }
    }

    /// 指定決定ノードのアクションラベル。
    #[must_use]
    pub fn actions(&self, node: usize) -> Option<&[Action]> {
        match self.nodes.get(node) {
            Some(Node::Decision { actions, .. }) => Some(actions),
            _ => None,
        }
    }

    /// コンボ総数。
    #[must_use]
    pub fn num_combos(&self) -> usize {
        self.n
    }
}

impl RiverSpot {
    /// ボード上にない全2枚コンボをカノニカル順（カードインデックス昇順ペア）で返す。
    // インデックスは常に 0..52 でパニックしない。
    #[allow(clippy::missing_panics_doc)]
    #[must_use]
    pub fn enumerate_combos(board: [Card; 5]) -> Vec<(Card, Card)> {
        let board_mask: u64 = board.iter().fold(0u64, |m, c| m | (1u64 << c.index()));
        let mut out = Vec::new();
        for a in 0..52u8 {
            if board_mask & (1 << a) != 0 {
                continue;
            }
            for b in (a + 1)..52u8 {
                if board_mask & (1 << b) != 0 {
                    continue;
                }
                out.push((Card::from_index(a).unwrap(), Card::from_index(b).unwrap()));
            }
        }
        out
    }

    /// river スポットを構築する。`range0`/`range1` は [`enumerate_combos`](Self::enumerate_combos)
    /// と同じ並び・同じ長さの重みベクトル。
    ///
    /// # Panics
    /// レンジ長がコンボ数と一致しない場合パニックする。
    #[must_use]
    pub fn new(
        board: [Card; 5],
        pot: f64,
        stack: f64,
        range0: Vec<f64>,
        range1: Vec<f64>,
        bet: BetConfig,
    ) -> Self {
        let pairs = Self::enumerate_combos(board);
        assert_eq!(range0.len(), pairs.len(), "range0 length mismatch");
        assert_eq!(range1.len(), pairs.len(), "range1 length mismatch");

        let combos: Vec<Combo> = pairs
            .iter()
            .map(|&(a, b)| Combo {
                cards: [a, b],
                mask: (1u64 << a.index()) | (1u64 << b.index()),
            })
            .collect();
        let ci: Vec<[usize; 2]> = pairs
            .iter()
            .map(|&(a, b)| [a.index() as usize, b.index() as usize])
            .collect();
        let strength: Vec<u32> = combos
            .iter()
            .map(|cb| {
                let cards = [
                    cb.cards[0],
                    cb.cards[1],
                    board[0],
                    board[1],
                    board[2],
                    board[3],
                    board[4],
                ];
                evaluate(&cards).raw()
            })
            .collect();
        let n = pairs.len();
        let mut sorted: Vec<usize> = (0..n).collect();
        sorted.sort_by_key(|&i| strength[i]);
        let active0: Vec<usize> = (0..n).filter(|&i| range0[i] > 0.0).collect();
        let active1: Vec<usize> = (0..n).filter(|&i| range1[i] > 0.0).collect();

        Self {
            pot,
            stack,
            combos,
            ci,
            strength,
            sorted,
            range0,
            range1,
            active0,
            active1,
            bet,
            n,
        }
    }

    /// コンボ (a, b) のインデックス（`a`/`b` の順不同）。
    #[must_use]
    pub fn combo_index(&self, a: Card, b: Card) -> Option<usize> {
        let mask = (1u64 << a.index()) | (1u64 << b.index());
        self.combos.iter().position(|c| c.mask == mask)
    }

    /// 学習して解を返す。
    #[must_use]
    pub fn solve(&self, iterations: usize) -> RiverSolution {
        let (nodes, root) = self.build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                Node::Decision { children, .. } => Accum::new(self.n, children.len()),
                _ => Accum::new(self.n, 0),
            })
            .collect();

        let range0 = self.range0.clone();
        let range1 = self.range1.clone();
        for t in 1..=iterations {
            // alternating DCFR: 各プレイヤーを順に更新（相手は現戦略で固定）。
            let d = Discount::dcfr(t);
            self.cfr(&nodes, &mut storage, root, &range0, &range1, 0, d);
            self.cfr(&nodes, &mut storage, root, &range0, &range1, 1, d);
        }

        // 平均戦略を確定。
        let avg: Vec<Vec<f64>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => acc.average_strategy(self.n),
                _ => Vec::new(),
            })
            .collect();

        let total_mass = self.total_deal_mass();
        let (cfv0, cfv1) = self.eval_avg(&nodes, &avg, root, &range0, &range1);
        let ev0 = weighted_sum(&self.range0, &cfv0, &self.active0) / total_mass;
        let ev1 = weighted_sum(&self.range1, &cfv1, &self.active1) / total_mass;

        let br_cfv0 = self.br_cfv(&nodes, &avg, 0, root, &range1);
        let br_cfv1 = self.br_cfv(&nodes, &avg, 1, root, &range0);
        let br0 = weighted_sum(&self.range0, &br_cfv0, &self.active0) / total_mass;
        let br1 = weighted_sum(&self.range1, &br_cfv1, &self.active1) / total_mass;

        let exploitability = f64::midpoint(br0 - ev0, br1 - ev1);

        RiverSolution {
            root,
            nodes,
            avg,
            n: self.n,
            game_value: ev0,
            exploitability,
        }
    }

    /// バケッティングの精度劣化を厳密解（ground truth）と比較して実測する。
    ///
    /// 手順：(1) 厳密に解く → 厳密戦略・exploitability。(2) 役の強さで `k` バケットに分け、
    /// 各決定ノードで同一バケットのコンボに「レンジ加重平均した厳密戦略」を強制（＝バケットが
    /// コンボを区別できない状況を再現）。(3) その崩した戦略を **実ゲーム（カード除去あり）** で
    /// best-response 評価して exploitability・EV・アクション変化率を測る。
    ///
    /// # Panics
    /// `k == 0` のときパニックする。
    #[must_use]
    pub fn measure_bucketing(&self, iterations: usize, k: usize) -> BucketMetrics {
        self.measure_bucketing_sweep(iterations, &[k])
            .pop()
            .expect("one k")
    }

    /// 複数の `k` をまとめて実測する（厳密解は1回だけ計算）。
    #[must_use]
    pub fn measure_bucketing_sweep(&self, iterations: usize, ks: &[usize]) -> Vec<BucketMetrics> {
        let (nodes, root) = self.build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                Node::Decision { children, .. } => Accum::new(self.n, children.len()),
                _ => Accum::new(self.n, 0),
            })
            .collect();
        let range0 = self.range0.clone();
        let range1 = self.range1.clone();
        for t in 1..=iterations {
            let d = Discount::dcfr(t);
            self.cfr(&nodes, &mut storage, root, &range0, &range1, 0, d);
            self.cfr(&nodes, &mut storage, root, &range0, &range1, 1, d);
        }
        let avg: Vec<Vec<f64>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => acc.average_strategy(self.n),
                _ => Vec::new(),
            })
            .collect();

        let mass = self.total_deal_mass();
        let (value_exact, exploit_exact) = self.eval_profile(&nodes, &avg, root, mass);

        ks.iter()
            .map(|&k| {
                let buckets = strength_buckets(&self.strength, k);
                let bu = buckets_used(&buckets);
                let bavg = self.collapse_buckets(&nodes, &avg, &buckets, bu);
                let (value_bucketed, exploit_bucketed) =
                    self.eval_profile(&nodes, &bavg, root, mass);
                BucketMetrics {
                    k_requested: k,
                    buckets_used: bu,
                    pot: self.pot,
                    exploit_exact,
                    exploit_bucketed,
                    value_exact,
                    value_bucketed,
                    action_flip_rate: self.flip_rate(&nodes, &avg, &bavg),
                }
            })
            .collect()
    }

    /// 与えた戦略プロファイル `avg` の (プレイヤー0期待値, exploitability) を実ゲームで評価する。
    fn eval_profile(&self, nodes: &[Node], avg: &[Vec<f64>], root: usize, mass: f64) -> (f64, f64) {
        let (cfv0, cfv1) = self.eval_avg(nodes, avg, root, &self.range0, &self.range1);
        let ev0 = weighted_sum(&self.range0, &cfv0, &self.active0) / mass;
        let ev1 = weighted_sum(&self.range1, &cfv1, &self.active1) / mass;
        let b0 = self.br_cfv(nodes, avg, 0, root, &self.range1);
        let b1 = self.br_cfv(nodes, avg, 1, root, &self.range0);
        let bv0 = weighted_sum(&self.range0, &b0, &self.active0) / mass;
        let bv1 = weighted_sum(&self.range1, &b1, &self.active1) / mass;
        (ev0, f64::midpoint(bv0 - ev0, bv1 - ev1))
    }

    /// 各決定ノードで、同一バケットのコンボにレンジ加重平均した戦略を割り当てる。
    fn collapse_buckets(
        &self,
        nodes: &[Node],
        avg: &[Vec<f64>],
        buckets: &[usize],
        bu: usize,
    ) -> Vec<Vec<f64>> {
        nodes
            .iter()
            .enumerate()
            .map(|(node, nd)| {
                let Node::Decision {
                    player, children, ..
                } = nd
                else {
                    return Vec::new();
                };
                let nact = children.len();
                let range = if *player == 0 {
                    &self.range0
                } else {
                    &self.range1
                };
                let mut bsum = vec![0.0; bu * nact];
                let mut bw = vec![0.0; bu];
                for c in 0..self.n {
                    let w = range[c];
                    if w <= 0.0 {
                        continue;
                    }
                    let b = buckets[c];
                    bw[b] += w;
                    for a in 0..nact {
                        bsum[b * nact + a] += w * avg[node][c * nact + a];
                    }
                }
                let mut out = vec![0.0; self.n * nact];
                for c in 0..self.n {
                    let b = buckets[c];
                    for a in 0..nact {
                        out[c * nact + a] = if bw[b] > 0.0 {
                            bsum[b * nact + a] / bw[b]
                        } else {
                            avg[node][c * nact + a]
                        };
                    }
                }
                out
            })
            .collect()
    }

    /// 厳密戦略とバケット崩し戦略で、トップアクションが変わったコンボの割合。
    fn flip_rate(&self, nodes: &[Node], avg: &[Vec<f64>], bavg: &[Vec<f64>]) -> f64 {
        let mut flips = 0usize;
        let mut total = 0usize;
        for (node, nd) in nodes.iter().enumerate() {
            let Node::Decision {
                player, children, ..
            } = nd
            else {
                continue;
            };
            let nact = children.len();
            let active = if *player == 0 {
                &self.active0
            } else {
                &self.active1
            };
            for &c in active {
                let base = c * nact;
                if argmax(&avg[node][base..base + nact]) != argmax(&bavg[node][base..base + nact]) {
                    flips += 1;
                }
                total += 1;
            }
        }
        if total == 0 {
            0.0
        } else {
            flips as f64 / total as f64
        }
    }

    /// 衝突しない配札の総質量 Σ range0[i]*range1[j]。
    fn total_deal_mass(&self) -> f64 {
        let mut total = 0.0;
        for &i in &self.active0 {
            let mi = self.combos[i].mask;
            for &j in &self.active1 {
                if mi & self.combos[j].mask == 0 {
                    total += self.range0[i] * self.range1[j];
                }
            }
        }
        total
    }

    // ---- ツリー構築 ----

    fn build_tree(&self) -> (Vec<Node>, usize) {
        let mut nodes = Vec::new();
        let root = self.build(&mut nodes, 0, 0.0, 0.0, 0.0);
        (nodes, root)
    }

    /// 決定ノードを構築する。`to_call == 0` は check＋bet、`> 0` は fold/call＋raise。
    /// `c0`/`c1` は各プレイヤーの street 拠出。手番プレイヤーだけで「チェックが
    /// showdown になるか」が決まる（OOP=先手のチェックは IP へ、IP のチェックは showdown）。
    fn build(&self, nodes: &mut Vec<Node>, player: usize, c0: f64, c1: f64, to_call: f64) -> usize {
        let inv = [c0, c1];
        let mut actions = Vec::new();
        let mut children = Vec::new();

        if to_call == 0.0 {
            // チェック
            actions.push(Action::Check);
            let check_child = if player == 0 {
                self.build(nodes, 1, c0, c1, 0.0)
            } else {
                push(nodes, Node::Showdown { c0, c1 })
            };
            children.push(check_child);
        } else {
            // フォールド
            actions.push(Action::Fold);
            children.push(push(
                nodes,
                Node::Fold {
                    folder: player,
                    c0,
                    c1,
                },
            ));
            // コール（相手の拠出に合わせる）
            actions.push(Action::Call);
            let call_to = inv[1 - player];
            let (nc0, nc1) = set_contrib(c0, c1, player, call_to);
            children.push(push(nodes, Node::Showdown { c0: nc0, c1: nc1 }));
        }

        // ベット / レイズ（目標 street 拠出 t を生成）
        for t in bet_targets(&self.bet, self.pot, self.stack, player, inv, to_call) {
            let (nc0, nc1) = set_contrib(c0, c1, player, t);
            let opp_to_call = t - inv[1 - player];
            let child = self.build(nodes, 1 - player, nc0, nc1, opp_to_call);
            actions.push(Action::Bet(t - inv[player]));
            children.push(child);
        }

        push(
            nodes,
            Node::Decision {
                player,
                actions,
                children,
            },
        )
    }

    // ---- CFR ----

    #[allow(clippy::too_many_arguments)]
    fn cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        node: usize,
        reach0: &[f64],
        reach1: &[f64],
        update_player: usize,
        disc: Discount,
    ) -> (Vec<f64>, Vec<f64>) {
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => (
                self.terminal_cfv(nodes, node, 0, reach1),
                self.terminal_cfv(nodes, node, 1, reach0),
            ),
            Node::Decision {
                player, children, ..
            } => {
                let player = *player;
                let nact = children.len();
                let strat = storage[node].current_strategy(self.n);
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f64>> = Vec::with_capacity(nact);
                let mut opp_cfv = vec![0.0; self.n];
                // 手番プレイヤーの到達確率スケール用バッファ（アクション間で再利用）。
                let mut ra = vec![0.0; self.n];
                for a in 0..nact {
                    ra.copy_from_slice(acting);
                    for c in 0..self.n {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.cfr(nodes, storage, children[a], &ra, reach1, update_player, disc)
                    } else {
                        self.cfr(nodes, storage, children[a], reach0, &ra, update_player, disc)
                    };
                    if player == 0 {
                        for c in 0..self.n {
                            opp_cfv[c] += c1v[c];
                        }
                        per_action.push(c0v);
                    } else {
                        for c in 0..self.n {
                            opp_cfv[c] += c0v[c];
                        }
                        per_action.push(c1v);
                    }
                }

                let mut node_acting = vec![0.0; self.n];
                for a in 0..nact {
                    for c in 0..self.n {
                        node_acting[c] += strat[c * nact + a] * per_action[a][c];
                    }
                }

                // alternating: 更新対象プレイヤーのノードだけ regret/累積戦略を更新。
                if player == update_player {
                    let accum = &mut storage[node];
                    for c in 0..self.n {
                        let base = c * nact;
                        for a in 0..nact {
                            // DCFR: 累積 regret を符号別に割引してから加算（負も保持）。f32 で保存。
                            let prev = f64::from(accum.regret[base + a]);
                            let d = if prev > 0.0 { disc.pos } else { disc.neg };
                            accum.regret[base + a] =
                                (prev * d + per_action[a][c] - node_acting[c]) as f32;
                            // 累積戦略を割引してから現戦略×到達を加算。
                            accum.strategy_sum[base + a] = (f64::from(accum.strategy_sum[base + a])
                                * disc.strat
                                + acting[c] * strat[base + a])
                                as f32;
                        }
                    }
                }

                if player == 0 {
                    (node_acting, opp_cfv)
                } else {
                    (opp_cfv, node_acting)
                }
            }
        }
    }

    /// 平均戦略での反実仮想値（更新なし）。ゲーム価値計算に使う。
    fn eval_avg(
        &self,
        nodes: &[Node],
        avg: &[Vec<f64>],
        node: usize,
        reach0: &[f64],
        reach1: &[f64],
    ) -> (Vec<f64>, Vec<f64>) {
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => (
                self.terminal_cfv(nodes, node, 0, reach1),
                self.terminal_cfv(nodes, node, 1, reach0),
            ),
            Node::Decision {
                player, children, ..
            } => {
                let player = *player;
                let nact = children.len();
                let strat = &avg[node];
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f64>> = Vec::with_capacity(nact);
                let mut opp_cfv = vec![0.0; self.n];
                for a in 0..nact {
                    let mut ra = acting.to_vec();
                    for c in 0..self.n {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.eval_avg(nodes, avg, children[a], &ra, reach1)
                    } else {
                        self.eval_avg(nodes, avg, children[a], reach0, &ra)
                    };
                    if player == 0 {
                        for c in 0..self.n {
                            opp_cfv[c] += c1v[c];
                        }
                        per_action.push(c0v);
                    } else {
                        for c in 0..self.n {
                            opp_cfv[c] += c0v[c];
                        }
                        per_action.push(c1v);
                    }
                }
                let mut node_acting = vec![0.0; self.n];
                for a in 0..nact {
                    for c in 0..self.n {
                        node_acting[c] += strat[c * nact + a] * per_action[a][c];
                    }
                }
                if player == 0 {
                    (node_acting, opp_cfv)
                } else {
                    (opp_cfv, node_acting)
                }
            }
        }
    }

    /// `br_player` がコンボ別に最善応答（相手は平均戦略）したときの cfv ベクトル。
    fn br_cfv(
        &self,
        nodes: &[Node],
        avg: &[Vec<f64>],
        br_player: usize,
        node: usize,
        opp_reach: &[f64],
    ) -> Vec<f64> {
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => {
                self.terminal_cfv(nodes, node, br_player, opp_reach)
            }
            Node::Decision {
                player, children, ..
            } => {
                if *player == br_player {
                    let active = if br_player == 0 {
                        &self.active0
                    } else {
                        &self.active1
                    };
                    let mut best = vec![f64::NEG_INFINITY; self.n];
                    for &ch in children {
                        let c = self.br_cfv(nodes, avg, br_player, ch, opp_reach);
                        for &x in active {
                            if c[x] > best[x] {
                                best[x] = c[x];
                            }
                        }
                    }
                    best
                } else {
                    let nact = children.len();
                    let strat = &avg[node];
                    let mut total = vec![0.0; self.n];
                    for a in 0..nact {
                        let mut r = opp_reach.to_vec();
                        for c in 0..self.n {
                            r[c] *= strat[c * nact + a];
                        }
                        let c = self.br_cfv(nodes, avg, br_player, children[a], &r);
                        for x in 0..self.n {
                            total[x] += c[x];
                        }
                    }
                    total
                }
            }
        }
    }

    // ---- 終端評価 ----

    fn terminal_cfv(
        &self,
        nodes: &[Node],
        node: usize,
        player: usize,
        opp_reach: &[f64],
    ) -> Vec<f64> {
        match &nodes[node] {
            Node::Showdown { c0, c1 } => {
                // 勝ち額 W・負け額 L・引き分け額（player 視点）。
                let (w, l, tie) = if player == 0 {
                    (self.pot + c1, *c0, (self.pot + c1 - c0) * 0.5)
                } else {
                    (self.pot + c0, *c1, (self.pot + c0 - c1) * 0.5)
                };
                crate::showdown::showdown_cfv(
                    &self.ci,
                    &self.sorted,
                    &self.strength,
                    opp_reach,
                    w,
                    l,
                    tie,
                )
            }
            Node::Fold { folder, c0, c1 } => {
                let u = fold_payoff(self.pot, player, *folder, *c0, *c1);
                crate::showdown::fold_cfv(&self.ci, opp_reach, u)
            }
            Node::Decision { .. } => unreachable!("terminal_cfv on decision node"),
        }
    }
}

/// バケッティング精度の実測結果。`exploit_*` はチップ単位（`pot` で割れば対ポット比）。
#[derive(Debug, Clone, Copy)]
pub struct BucketMetrics {
    pub k_requested: usize,
    pub buckets_used: usize,
    pub pot: f64,
    /// 厳密解の exploitability（≈0）。
    pub exploit_exact: f64,
    /// バケット崩し戦略の実ゲーム exploitability。
    pub exploit_bucketed: f64,
    pub value_exact: f64,
    pub value_bucketed: f64,
    /// トップアクションが変わったコンボの割合（0..1）。
    pub action_flip_rate: f64,
}

/// ノードを追加して id を返す。
fn push(nodes: &mut Vec<Node>, node: Node) -> usize {
    nodes.push(node);
    nodes.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// レンジ重み0のダミースポット（`bet_targets` はレンジ非依存なので可）。
    fn spot(pot: f64, stack: f64, bet: BetConfig) -> RiverSpot {
        let board = [0u8, 4, 8, 12, 16].map(|i| Card::from_index(i).unwrap());
        let pairs = RiverSpot::enumerate_combos(board);
        let zeros = vec![0.0; pairs.len()];
        RiverSpot::new(board, pot, stack, zeros.clone(), zeros, bet)
    }

    #[test]
    fn bet_targets_first_in() {
        // pot=10, stack=100, ベット 50%/100% + all-in → 拠出目標 5/10/100。
        let s = spot(
            10.0,
            100.0,
            BetConfig {
                bet_fractions: vec![0.5, 1.0],
                raise_fractions: vec![1.0],
                commit_spr: 1.0,
                allow_allin: true,
            },
        );
        assert_eq!(
            bet_targets(&s.bet, s.pot, s.stack, 0, [0.0, 0.0], 0.0),
            vec![5.0, 10.0, 100.0]
        );
    }

    #[test]
    fn commit_snaps_bet_to_allin() {
        // pot=10, stack=20。ポットベット(10)はコール後 SPR=10/30≤1 なので all-in(20) にスナップ。
        let s = spot(
            10.0,
            20.0,
            BetConfig {
                bet_fractions: vec![1.0],
                raise_fractions: vec![],
                commit_spr: 1.0,
                allow_allin: false,
            },
        );
        assert_eq!(
            bet_targets(&s.bet, s.pot, s.stack, 0, [0.0, 0.0], 0.0),
            vec![20.0]
        );
    }

    #[test]
    fn raise_respects_min_raise_and_commit() {
        // player1 が player0 のベット10に直面。pot_now=20, コール後ポット=30。
        // ポットレイズ目標 = 10 + 30 = 40 → コール後 SPR=60/90≤1 で all-in(100) にスナップ。
        let s = spot(
            10.0,
            100.0,
            BetConfig {
                bet_fractions: vec![1.0],
                raise_fractions: vec![1.0],
                commit_spr: 1.0,
                allow_allin: false,
            },
        );
        assert_eq!(
            bet_targets(&s.bet, s.pot, s.stack, 1, [10.0, 0.0], 10.0),
            vec![100.0]
        );
    }
}
