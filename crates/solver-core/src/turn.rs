//! turn サブゲームソルバー（turn+river を1つの vectorized CFR として解く）。
//!
//! turn のベッティングが「リバーを見る」形で閉じると、**チャンスノード**（リバー配布）を
//! 経て各リバーカードの river ベッティング部分木へ入る。これによりリバーの全ランナウトを
//! 内包し、後退帰納が自動で効く（リバー価値が turn の戦略へ反映される）。
//!
//! チャンスの正規化：ヒーロー/相手が各2枚を占めるため、配られ得るリバーは
//! 52 − 4(board) − 2 − 2 = 44 枚。コンボ c から見て c を含むリバーは不可（reach=0）。
//!
//! ベットサイズ・ショーダウンは [`crate::betting`] / [`crate::showdown`] を river と共有する。

#![allow(clippy::cast_precision_loss)]
#![allow(clippy::many_single_char_names)]
// コンボ添字でのループは数学的に明快なため許可。
#![allow(clippy::needless_range_loop)]

use std::thread;

use crate::betting::{BetConfig, bet_targets, set_contrib};
use crate::card::Card;
use crate::eval::evaluate;
use crate::vcfr::{Accum, Discount, fold_payoff, weighted_sum};

/// turn ノードのストリート文脈（クローズ時の遷移先を決める）。
#[derive(Debug, Clone, Copy)]
enum Street {
    Turn,
    /// リバー（保持するのはリバーカードのスロット番号）。
    River(usize),
}

#[derive(Debug)]
enum Node {
    /// ショーダウン終端。`river` はリバーカードのスロット（強さ表の選択）。
    Showdown {
        c0: f64,
        c1: f64,
        river: usize,
    },
    Fold {
        folder: usize,
        c0: f64,
        c1: f64,
    },
    /// リバー配布。`children[k]` はリバーカード `cards[k]` に対応する部分木の根、
    /// `ranges[k]` はその部分木が占める storage ノードID範囲 [start, end]（並列分割用）。
    Chance {
        children: Vec<usize>,
        cards: Vec<usize>,
        ranges: Vec<(usize, usize)>,
    },
    Decision {
        player: usize,
        children: Vec<usize>,
    },
}

/// turn サブゲームの設定。
#[derive(Debug)]
pub struct TurnSpot {
    pot: f64,
    stack: f64,
    n: usize,
    ci: Vec<[usize; 2]>,
    masks: Vec<u64>,
    range0: Vec<f64>,
    range1: Vec<f64>,
    active0: Vec<usize>,
    active1: Vec<usize>,
    /// 未見のリバーカード（カードインデックス）。
    rivers: Vec<usize>,
    /// リバースロットごとのコンボ強さ（ブロックされるコンボは 0）。
    strength: Vec<Vec<u32>>,
    /// リバースロットごとの強さ昇順インデックス。
    sorted: Vec<Vec<usize>>,
    bet: BetConfig,
    /// チャンス正規化定数（配られ得るリバー枚数）= 52 − 4 − 2 − 2 = 44。
    chance_norm: f64,
    /// チャンスノードでのリバー並列度（論理コア数）。
    threads: usize,
}

/// turn の解（ゲーム価値・exploitability）。
#[derive(Debug)]
pub struct TurnSolution {
    /// プレイヤー0の期待利得（チップ、配札確率で正規化）。
    pub game_value: f64,
    /// 平均戦略プロファイルの exploitability。
    pub exploitability: f64,
}

impl TurnSpot {
    /// turn ボード（4枚）上にない全2枚コンボをカノニカル順で返す。
    #[allow(clippy::missing_panics_doc)]
    #[must_use]
    pub fn enumerate_combos(board: [Card; 4]) -> Vec<(Card, Card)> {
        let bmask: u64 = board.iter().fold(0u64, |m, c| m | (1u64 << c.index()));
        let mut out = Vec::new();
        for a in 0..52u8 {
            if bmask & (1 << a) != 0 {
                continue;
            }
            for b in (a + 1)..52u8 {
                if bmask & (1 << b) != 0 {
                    continue;
                }
                out.push((Card::from_index(a).unwrap(), Card::from_index(b).unwrap()));
            }
        }
        out
    }

    /// turn スポットを構築する。`range0`/`range1` は [`enumerate_combos`](Self::enumerate_combos)
    /// と同じ並び・同じ長さの重みベクトル。
    ///
    /// # Panics
    /// レンジ長がコンボ数と一致しない場合パニックする。
    #[allow(clippy::missing_panics_doc)]
    #[must_use]
    pub fn new(
        board: [Card; 4],
        pot: f64,
        stack: f64,
        range0: Vec<f64>,
        range1: Vec<f64>,
        bet: BetConfig,
    ) -> Self {
        let pairs = Self::enumerate_combos(board);
        let n = pairs.len();
        assert_eq!(range0.len(), n, "range0 length mismatch");
        assert_eq!(range1.len(), n, "range1 length mismatch");

        let ci: Vec<[usize; 2]> = pairs
            .iter()
            .map(|&(a, b)| [a.index() as usize, b.index() as usize])
            .collect();
        let masks: Vec<u64> = ci.iter().map(|c| (1u64 << c[0]) | (1u64 << c[1])).collect();

        let bmask: u64 = board.iter().fold(0u64, |m, c| m | (1u64 << c.index()));
        let rivers: Vec<usize> = (0..52usize).filter(|&i| bmask & (1u64 << i) == 0).collect();

        // 各リバーカードについて強さ表と昇順インデックスを用意。
        let mut strength = Vec::with_capacity(rivers.len());
        let mut sorted = Vec::with_capacity(rivers.len());
        for &rc in &rivers {
            let rcard = Card::from_index(u8::try_from(rc).unwrap()).unwrap();
            let str_r: Vec<u32> = pairs
                .iter()
                .enumerate()
                .map(|(idx, &(a, b))| {
                    if masks[idx] & (1u64 << rc) != 0 {
                        0 // リバーカードを含むコンボは不可
                    } else {
                        evaluate(&[a, b, board[0], board[1], board[2], board[3], rcard]).raw()
                    }
                })
                .collect();
            let mut srt: Vec<usize> = (0..n).collect();
            srt.sort_by_key(|&i| str_r[i]);
            strength.push(str_r);
            sorted.push(srt);
        }

        let active0: Vec<usize> = (0..n).filter(|&i| range0[i] > 0.0).collect();
        let active1: Vec<usize> = (0..n).filter(|&i| range1[i] > 0.0).collect();
        let chance_norm = 44.0; // 52 − 4(board) − 2(hero) − 2(opp)
        let threads = thread::available_parallelism().map_or(1, std::num::NonZero::get);

        Self {
            pot,
            stack,
            n,
            ci,
            masks,
            range0,
            range1,
            active0,
            active1,
            rivers,
            strength,
            sorted,
            bet,
            chance_norm,
            threads,
        }
    }

    /// 学習して解（ゲーム価値・exploitability）を返す。
    #[must_use]
    pub fn solve(&self, iterations: usize) -> TurnSolution {
        let (nodes, root) = self.build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                Node::Decision { children, .. } => Accum::new(self.n, children.len()),
                _ => Accum::new(self.n, 0),
            })
            .collect();

        let r0 = self.range0.clone();
        let r1 = self.range1.clone();
        for t in 1..=iterations {
            let d = Discount::dcfr(t);
            self.cfr(&nodes, &mut storage, 0, root, &r0, &r1, 0, d);
            self.cfr(&nodes, &mut storage, 0, root, &r0, &r1, 1, d);
        }

        let avg: Vec<Vec<f64>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => acc.average_strategy(self.n),
                _ => Vec::new(),
            })
            .collect();

        let total_mass = self.total_deal_mass();
        let (cfv0, cfv1) = self.eval_avg(&nodes, &avg, root, &r0, &r1);
        let ev0 = weighted_sum(&self.range0, &cfv0, &self.active0) / total_mass;
        let ev1 = weighted_sum(&self.range1, &cfv1, &self.active1) / total_mass;

        let br0 = self.br_cfv(&nodes, &avg, 0, root, &r1);
        let br1 = self.br_cfv(&nodes, &avg, 1, root, &r0);
        let bv0 = weighted_sum(&self.range0, &br0, &self.active0) / total_mass;
        let bv1 = weighted_sum(&self.range1, &br1, &self.active1) / total_mass;

        TurnSolution {
            game_value: ev0,
            exploitability: f64::midpoint(bv0 - ev0, bv1 - ev1),
        }
    }

    fn total_deal_mass(&self) -> f64 {
        let mut total = 0.0;
        for &i in &self.active0 {
            for &j in &self.active1 {
                if self.masks[i] & self.masks[j] == 0 {
                    total += self.range0[i] * self.range1[j];
                }
            }
        }
        total
    }

    // ---- ツリー構築 ----

    fn build_tree(&self) -> (Vec<Node>, usize) {
        let mut nodes = Vec::new();
        let root = self.build(&mut nodes, 0, 0.0, 0.0, 0.0, Street::Turn);
        (nodes, root)
    }

    fn build(
        &self,
        nodes: &mut Vec<Node>,
        player: usize,
        c0: f64,
        c1: f64,
        to_call: f64,
        street: Street,
    ) -> usize {
        let inv = [c0, c1];
        let mut children = Vec::new();

        if to_call == 0.0 {
            let child = if player == 0 {
                self.build(nodes, 1, c0, c1, 0.0, street)
            } else {
                self.close(nodes, c0, c1, street)
            };
            children.push(child);
        } else {
            children.push(push(
                nodes,
                Node::Fold {
                    folder: player,
                    c0,
                    c1,
                },
            ));
            let call_to = inv[1 - player];
            let (nc0, nc1) = set_contrib(c0, c1, player, call_to);
            children.push(self.close(nodes, nc0, nc1, street));
        }

        for t in bet_targets(&self.bet, self.pot, self.stack, player, inv, to_call) {
            let (nc0, nc1) = set_contrib(c0, c1, player, t);
            let opp_to_call = t - inv[1 - player];
            let child = self.build(nodes, 1 - player, nc0, nc1, opp_to_call, street);
            children.push(child);
        }

        push(nodes, Node::Decision { player, children })
    }

    /// ベッティングが閉じたときの遷移：turn ならリバー配布チャンス、river ならショーダウン。
    fn close(&self, nodes: &mut Vec<Node>, c0: f64, c1: f64, street: Street) -> usize {
        match street {
            Street::River(slot) => push(
                nodes,
                Node::Showdown {
                    c0,
                    c1,
                    river: slot,
                },
            ),
            Street::Turn => self.build_chance(nodes, c0, c1),
        }
    }

    /// リバー配布チャンスノードを作る。残スタックがあれば river ベッティングへ、
    /// なければ（all-in）直接ショーダウンへ。
    fn build_chance(&self, nodes: &mut Vec<Node>, ct0: f64, ct1: f64) -> usize {
        let remaining = self.stack - ct0.max(ct1);
        let mut children = Vec::with_capacity(self.rivers.len());
        let mut ranges = Vec::with_capacity(self.rivers.len());
        for slot in 0..self.rivers.len() {
            let start = nodes.len();
            let child = if remaining <= 1e-9 {
                push(
                    nodes,
                    Node::Showdown {
                        c0: ct0,
                        c1: ct1,
                        river: slot,
                    },
                )
            } else {
                self.build(nodes, 0, ct0, ct1, 0.0, Street::River(slot))
            };
            // 部分木はこのループで連続して push されるので [start, child] が範囲。
            ranges.push((start, child));
            children.push(child);
        }
        push(
            nodes,
            Node::Chance {
                children,
                cards: self.rivers.clone(),
                ranges,
            },
        )
    }

    // ---- CFR ----

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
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
            Node::Chance {
                children,
                cards,
                ranges,
            } => self.chance_cfr(
                nodes,
                storage,
                offset,
                children,
                cards,
                ranges,
                reach0,
                reach1,
                update_player,
                disc,
            ),
            Node::Decision { player, children } => {
                let player = *player;
                let nact = children.len();
                let strat = storage[node - offset].current_strategy(self.n);
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f64>> = Vec::with_capacity(nact);
                let mut opp_cfv = vec![0.0; self.n];
                let mut ra = vec![0.0; self.n];
                for a in 0..nact {
                    ra.copy_from_slice(acting);
                    for c in 0..self.n {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.cfr(
                            nodes,
                            storage,
                            offset,
                            children[a],
                            &ra,
                            reach1,
                            update_player,
                            disc,
                        )
                    } else {
                        self.cfr(
                            nodes,
                            storage,
                            offset,
                            children[a],
                            reach0,
                            &ra,
                            update_player,
                            disc,
                        )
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

                if player == update_player {
                    let accum = &mut storage[node - offset];
                    for c in 0..self.n {
                        let base = c * nact;
                        for a in 0..nact {
                            // DCFR: 累積 regret を符号別に割引してから加算（負も保持）。f32 で保存。
                            let prev = f64::from(accum.regret[base + a]);
                            let d = if prev > 0.0 { disc.pos } else { disc.neg };
                            accum.regret[base + a] =
                                (prev * d + per_action[a][c] - node_acting[c]) as f32;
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

    /// チャンス（リバー配布）ノード。各リバー部分木は独立かつ storage 上で連続範囲を
    /// 占めるので、`split_at_mut` で重ならない可変スライスに分け `thread::scope` で並列実行する。
    #[allow(clippy::too_many_arguments)]
    fn chance_cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
        children: &[usize],
        cards: &[usize],
        ranges: &[(usize, usize)],
        reach0: &[f64],
        reach1: &[f64],
        update_player: usize,
        disc: Discount,
    ) -> (Vec<f64>, Vec<f64>) {
        let nchild = children.len();

        // 各子のブロック済み到達確率を事前計算。
        let mut child_r0 = Vec::with_capacity(nchild);
        let mut child_r1 = Vec::with_capacity(nchild);
        for &rc in cards {
            let bit = 1u64 << rc;
            let mut r0 = reach0.to_vec();
            let mut r1 = reach1.to_vec();
            for c in 0..self.n {
                if self.masks[c] & bit != 0 {
                    r0[c] = 0.0;
                    r1[c] = 0.0;
                }
            }
            child_r0.push(r0);
            child_r1.push(r1);
        }

        // storage を子の連続範囲ごとに重ならない可変スライスへ分割。
        let s0 = ranges[0].0;
        let e_last = ranges[nchild - 1].1;
        let block = &mut storage[(s0 - offset)..=(e_last - offset)];
        let mut child_slices: Vec<&mut [Accum]> = Vec::with_capacity(nchild);
        let mut rest = block;
        for &(s, e) in ranges {
            let (head, tail) = rest.split_at_mut(e - s + 1);
            child_slices.push(head);
            rest = tail;
        }

        // 並列ジョブ（子ごとに結果を埋める）。
        let mut jobs: Vec<Job> = child_slices
            .into_iter()
            .enumerate()
            .map(|(k, slice)| Job {
                child: children[k],
                offset: ranges[k].0,
                slice,
                r0: &child_r0[k],
                r1: &child_r1[k],
                result: (Vec::new(), Vec::new()),
            })
            .collect();

        let chunk = nchild.div_ceil(self.threads.max(1));
        thread::scope(|scope| {
            for group in jobs.chunks_mut(chunk) {
                scope.spawn(|| {
                    for job in group.iter_mut() {
                        job.result = self.cfr(
                            nodes,
                            job.slice,
                            job.offset,
                            job.child,
                            job.r0,
                            job.r1,
                            update_player,
                            disc,
                        );
                    }
                });
            }
        });

        // チャンス平均（リバーカードを含むコンボは除外、1/44 で正規化）。
        let mut cfv0 = vec![0.0; self.n];
        let mut cfv1 = vec![0.0; self.n];
        for (k, job) in jobs.iter().enumerate() {
            let bit = 1u64 << cards[k];
            let (c0v, c1v) = &job.result;
            for c in 0..self.n {
                if self.masks[c] & bit == 0 {
                    cfv0[c] += c0v[c];
                    cfv1[c] += c1v[c];
                }
            }
        }
        let inv = 1.0 / self.chance_norm;
        for c in 0..self.n {
            cfv0[c] *= inv;
            cfv1[c] *= inv;
        }
        (cfv0, cfv1)
    }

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
            Node::Chance {
                children, cards, ..
            } => {
                let mut cfv0 = vec![0.0; self.n];
                let mut cfv1 = vec![0.0; self.n];
                let mut r0 = vec![0.0; self.n];
                let mut r1 = vec![0.0; self.n];
                for (k, &child) in children.iter().enumerate() {
                    let bit = 1u64 << cards[k];
                    r0.copy_from_slice(reach0);
                    r1.copy_from_slice(reach1);
                    for c in 0..self.n {
                        if self.masks[c] & bit != 0 {
                            r0[c] = 0.0;
                            r1[c] = 0.0;
                        }
                    }
                    let (c0v, c1v) = self.eval_avg(nodes, avg, child, &r0, &r1);
                    for c in 0..self.n {
                        if self.masks[c] & bit == 0 {
                            cfv0[c] += c0v[c];
                            cfv1[c] += c1v[c];
                        }
                    }
                }
                let inv = 1.0 / self.chance_norm;
                for c in 0..self.n {
                    cfv0[c] *= inv;
                    cfv1[c] *= inv;
                }
                (cfv0, cfv1)
            }
            Node::Decision {
                player, children, ..
            } => {
                let player = *player;
                let nact = children.len();
                let strat = &avg[node];
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f64>> = Vec::with_capacity(nact);
                let mut opp_cfv = vec![0.0; self.n];
                let mut ra = vec![0.0; self.n];
                for a in 0..nact {
                    ra.copy_from_slice(acting);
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
            Node::Chance {
                children, cards, ..
            } => {
                let mut cfv = vec![0.0; self.n];
                let mut oppr = vec![0.0; self.n];
                for (k, &child) in children.iter().enumerate() {
                    let bit = 1u64 << cards[k];
                    oppr.copy_from_slice(opp_reach);
                    for c in 0..self.n {
                        if self.masks[c] & bit != 0 {
                            oppr[c] = 0.0;
                        }
                    }
                    let cv = self.br_cfv(nodes, avg, br_player, child, &oppr);
                    for c in 0..self.n {
                        if self.masks[c] & bit == 0 {
                            cfv[c] += cv[c];
                        }
                    }
                }
                let inv = 1.0 / self.chance_norm;
                for c in 0..self.n {
                    cfv[c] *= inv;
                }
                cfv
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
                        let cv = self.br_cfv(nodes, avg, br_player, ch, opp_reach);
                        for &x in active {
                            if cv[x] > best[x] {
                                best[x] = cv[x];
                            }
                        }
                    }
                    best
                } else {
                    let nact = children.len();
                    let strat = &avg[node];
                    let mut total = vec![0.0; self.n];
                    let mut r = vec![0.0; self.n];
                    for a in 0..nact {
                        r.copy_from_slice(opp_reach);
                        for c in 0..self.n {
                            r[c] *= strat[c * nact + a];
                        }
                        let cv = self.br_cfv(nodes, avg, br_player, children[a], &r);
                        for c in 0..self.n {
                            total[c] += cv[c];
                        }
                    }
                    total
                }
            }
        }
    }

    fn terminal_cfv(
        &self,
        nodes: &[Node],
        node: usize,
        player: usize,
        opp_reach: &[f64],
    ) -> Vec<f64> {
        match &nodes[node] {
            Node::Showdown { c0, c1, river } => {
                let (w, l, tie) = if player == 0 {
                    (self.pot + c1, *c0, (self.pot + c1 - c0) * 0.5)
                } else {
                    (self.pot + c0, *c1, (self.pot + c0 - c1) * 0.5)
                };
                crate::showdown::showdown_cfv(
                    &self.ci,
                    &self.sorted[*river],
                    &self.strength[*river],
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
            Node::Decision { .. } | Node::Chance { .. } => {
                unreachable!("terminal_cfv on non-terminal node")
            }
        }
    }
}

/// チャンス並列実行の1ジョブ（1リバー部分木）。`result` をスレッドが埋める。
struct Job<'a> {
    child: usize,
    offset: usize,
    slice: &'a mut [Accum],
    r0: &'a [f64],
    r1: &'a [f64],
    result: (Vec<f64>, Vec<f64>),
}

fn push(nodes: &mut Vec<Node>, node: Node) -> usize {
    nodes.push(node);
    nodes.len() - 1
}
