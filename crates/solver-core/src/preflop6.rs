//! 6max 100bb プリフロップ・ソルバー（HU 限定抽象化）。
//!
//! 6 席（UTG/HJ/CO/BTN/SB/BB）が順にアクションする逐次ゲームを多人数 CFR+ で解く。
//! **抽象化（[[postflop-architecture-and-bucketing]] のユーザー合意）**:
//! - 各席は RFI（fold / open 2.5）。オープンに対し後ろの席は fold / **call（コールドコール）** /
//!   3bet。**3way は作らない**：コーラーは1人まで（以降はオーバーコール不可で fold/squeeze）、
//!   3bet/squeeze が入れば必ず HU に畳む（squeeze 時はコーラーが降り opener vs squeezer・
//!   コーラー拠出は死に金）。よって全ポットが HU → ペアワイズエクイティ終端を再利用でき、
//!   HU 専用のポストフロップと整合。コールドコールを許すことでオープンが IP フラットされ得る分、
//!   RFI が実戦寄りに広がる。
//! - 固定ベットサイズ（open 2.5 / 3bet 11 / 4bet 25 / jam 100）。
//!
//! トレードオフ: コールドコール/スクイーズを落とすため実戦よりやや異なる（特に中間席の
//! フラット）。ただしこのツールはマルチウェイのポストフロップを持たないので整合的。
//!
//! 多人数 CFR の反実仮想値: 反実仮想到達は「他席の到達質量の積」で重み付け（独立近似・
//! 席間カード除去は無視＝プリフロでは小さい）。HU 終端なので役依存は高々2席。

#![allow(clippy::cast_precision_loss)]
#![allow(clippy::many_single_char_names)]

use crate::hand::StartingHand;
use crate::preflop::equity_matrix;
use crate::vcfr::Accum;

const NSEATS: usize = 6;
/// 席インデックス: 0=UTG,1=HJ,2=CO,3=BTN,4=SB,5=BB。
const SB: usize = 4;
const BB: usize = 5;

/// ポジション補正の調整つまみ: IP（後で動く席）の see-flop ポット取り分への加算。0.0=純エクイティ。
/// 実測では RFI 幅への影響は小さい（マージナルなオープンはフロップを見ず3betに降りるため）。
const IP_EDGE: f64 = 0.05;
/// アグレッサー（最後のレイザー＝イニシアチブ）の see-flop ポット取り分への加算。早い位置の
/// オープナーが3betプレッシャーに耐えられ RFI が広がる。0.0=無効。
const AGGRO_EDGE: f64 = 0.03;

const OPEN: f64 = 2.5;
const THREE_BET: f64 = 11.0;
const FOUR_BET: f64 = 25.0;
const JAM: f64 = 100.0;

/// ポジション名（席インデックス順）。
pub const SEAT_NAMES: [&str; NSEATS] = ["UTG", "HJ", "CO", "BTN", "SB", "BB"];
/// ポストフロップのアクション順（先に動く＝OOP）: SB,BB,UTG,HJ,CO,BTN。
const POST_ORDER: [usize; NSEATS] = [4, 5, 0, 1, 2, 3];

/// ポストフロップ優先度（小さいほど先に動く＝OOP）。
fn post_priority(seat: usize) -> usize {
    POST_ORDER.iter().position(|&s| s == seat).unwrap()
}

#[derive(Debug, Clone, Copy)]
enum TKind {
    /// 全員降りて `winner` がアンコンテステッドで取る。
    Uncontested { winner: usize },
    /// 席 `a` vs `b` の HU ショーダウン（`realized`<1=フロップへ, 1.0=オールイン）。
    /// `ag`=最後のレイザー（イニシアチブ）席。
    Showdown { a: usize, b: usize, realized: f64, ag: usize },
}

#[derive(Debug)]
enum Node {
    Decision {
        seat: usize,
        children: Vec<usize>,
        /// 子と同順のアクションラベル（ナビ表示用）。
        labels: Vec<&'static str>,
        /// 手番席の残スタック（= 100 − これまでの拠出）。
        stack: f64,
    },
    Terminal {
        c: [f64; NSEATS],
        kind: TKind,
    },
}

/// 6max プリフロ・ソルバー。
#[derive(Debug)]
pub struct SixMaxPreflop {
    hands: Vec<StartingHand>,
    p: Vec<f64>,      // クラス配札確率（合計1）。
    equity: Vec<f64>, // 169*169。
    n: usize,
    realization: f64,
}

/// 1 つの HU ポストフロップ局面（オープナー席 × ディフェンダー席 × レベル）。
#[derive(Debug, Clone)]
pub struct Spot6 {
    pub oop_seat: usize,
    pub ip_seat: usize,
    /// "srp" | "3bet" | "4bet"。
    pub level: String,
    pub pot: f64,
    pub stack: f64,
    /// OOP のクラス到達頻度（長さ169・0..1）。
    pub oop: Vec<f64>,
    pub ip: Vec<f64>,
}

/// 6max プリフロ解。
#[derive(Debug)]
pub struct SixMaxSolution {
    pub hands: Vec<StartingHand>,
    /// 席ごとの RFI（オープン）頻度（長さ169）。
    pub rfi: Vec<Vec<f64>>,
    /// HU ポストフロップ局面の一覧。
    pub spots: Vec<Spot6>,
    // ナビゲーション用（プリフロ・ツリーの全ノード戦略を辿る）。
    nodes: Vec<Node>,
    avg: Vec<Vec<f64>>,
    root: usize,
    p: Vec<f64>,
    /// see-flop 終端ノード id → spots のインデックス。
    spot_nodes: Vec<usize>,
}

/// プリフロ・ノードのビュー（ブレッドクラム表示用）。
#[derive(Debug)]
pub struct PfNodeView {
    /// "decision" | "flop" | "end"。
    pub kind: String,
    /// decision: 手番の席インデックス。
    pub seat: Option<usize>,
    /// decision: 手番席の残スタック。
    pub stack: f64,
    /// decision: アクションラベル（子と同順）。
    pub actions: Vec<String>,
    /// decision: クラスごとの戦略 `[class][action]`（[`StartingHand::all`] 順）。
    pub strategy: Vec<Vec<f64>>,
    /// decision: 手番がこのノードに到達する各クラスの重み（0..1・グリッド高さ用）。
    pub weight: Vec<f64>,
    /// flop: 突入する spots のインデックス（postflop ナビへ）。
    pub spot_id: Option<usize>,
    /// end: 終了理由（"fold around" 等）の簡易表示。
    pub note: String,
}

impl SixMaxPreflop {
    #[must_use]
    pub fn new(samples: usize, realization: f64) -> Self {
        let (hands, p, equity) = equity_matrix(samples);
        let n = hands.len();
        Self {
            hands,
            p,
            equity,
            n,
            realization,
        }
    }

    fn eq(&self, i: usize, j: usize) -> f64 {
        self.equity[i * self.n + j]
    }

    // ---- ツリー構築 ----

    fn build_tree(&self) -> (Vec<Node>, usize, [usize; NSEATS]) {
        let mut t: Vec<Node> = Vec::new();
        let mut rfi_node = [usize::MAX; NSEATS];
        let mut c0 = [0.0; NSEATS];
        c0[SB] = 0.5;
        c0[BB] = 1.0;
        let root = self.build_open(&mut t, 0, c0, &mut rfi_node);
        (t, root, rfi_node)
    }

    /// 席 `seat`（0..=SB）が未オープン局面で fold / open を決める。
    fn build_open(
        &self,
        t: &mut Vec<Node>,
        seat: usize,
        c: [f64; NSEATS],
        rfi: &mut [usize; NSEATS],
    ) -> usize {
        // fold 枝。
        let fold_child = if seat < SB {
            self.build_open(t, seat + 1, c, rfi)
        } else {
            // SB が降りる → BB がアンコンテステッドで取る。
            push(t, Node::Terminal { c, kind: TKind::Uncontested { winner: BB } })
        };
        // open 枝。
        let mut co = c;
        co[seat] = OPEN;
        let open_child = self.build_after_open(t, seat, seat + 1, co);

        let node = push(
            t,
            Node::Decision {
                seat,
                children: vec![fold_child, open_child],
                labels: vec!["Fold", "Raise 2.5"],
                stack: JAM - c[seat],
            },
        );
        rfi[seat] = node;
        node
    }

    /// オープンに対し席 `resp`（opener+1..=BB・**まだコーラー無し**）が応答する。
    /// fold / call(コールドコール) / 3bet。call すると `build_after_call` へ（1人だけ）。
    fn build_after_open(
        &self,
        t: &mut Vec<Node>,
        opener: usize,
        resp: usize,
        c: [f64; NSEATS],
    ) -> usize {
        if resp > BB {
            // 全員降りた → オープナーが取る。
            return push(t, Node::Terminal { c, kind: TKind::Uncontested { winner: opener } });
        }
        let fold_child = self.build_after_open(t, opener, resp + 1, c);
        let mut c3 = c;
        c3[resp] = THREE_BET;
        let tb_child = self.build_faces_3bet(t, opener, resp, c3);
        // コールドコール（HU を保つため1人だけ・以降は fold/squeeze）。
        let mut cc = c;
        cc[resp] = OPEN;
        let call_child = self.build_after_call(t, opener, resp, resp + 1, cc);
        push(
            t,
            Node::Decision {
                seat: resp,
                children: vec![fold_child, call_child, tb_child],
                labels: vec!["Fold", "Call", "3bet"],
                stack: JAM - c[resp],
            },
        )
    }

    /// オープン＋1コール済み。残る席 `resp` は fold / 3bet(スクイーズ) のみ（オーバーコール無し）。
    /// 全員降りれば HU フロップ（opener vs caller）。スクイーズが入れば caller は降りて
    /// opener vs squeezer の HU（caller の拠出は死に金）。
    fn build_after_call(
        &self,
        t: &mut Vec<Node>,
        opener: usize,
        caller: usize,
        resp: usize,
        c: [f64; NSEATS],
    ) -> usize {
        if resp > BB {
            // HU フロップ：opener vs caller。
            return push(
                t,
                Node::Terminal {
                    c,
                    kind: TKind::Showdown { a: opener, b: caller, realized: self.realization, ag: opener },
                },
            );
        }
        let fold_child = self.build_after_call(t, opener, caller, resp + 1, c);
        // スクイーズ：caller は降りる前提 → opener vs squeezer の HU（caller 拠出は死に金）。
        let mut cs = c;
        cs[resp] = THREE_BET;
        let sq_child = self.build_faces_3bet(t, opener, resp, cs);
        push(
            t,
            Node::Decision {
                seat: resp,
                children: vec![fold_child, sq_child],
                labels: vec!["Fold", "3bet"],
                stack: JAM - c[resp],
            },
        )
    }

    /// オープナーが 3bet に応答: fold / call(SRP相当=3betポット) / 4bet。
    fn build_faces_3bet(
        &self,
        t: &mut Vec<Node>,
        opener: usize,
        tb: usize,
        c: [f64; NSEATS],
    ) -> usize {
        let fold_child = push(t, Node::Terminal { c, kind: TKind::Uncontested { winner: tb } });
        let mut cc = c;
        cc[opener] = THREE_BET;
        let call_child = push(
            t,
            Node::Terminal {
                c: cc,
                kind: TKind::Showdown { a: opener, b: tb, realized: self.realization, ag: tb },
            },
        );
        let mut c4 = c;
        c4[opener] = FOUR_BET;
        let fb_child = self.build_faces_4bet(t, opener, tb, c4);
        push(
            t,
            Node::Decision {
                seat: opener,
                children: vec![fold_child, call_child, fb_child],
                labels: vec!["Fold", "Call", "4bet"],
                stack: JAM - c[opener],
            },
        )
    }

    /// 3bettor が 4bet に応答: fold / call(4betポット) / jam。
    fn build_faces_4bet(
        &self,
        t: &mut Vec<Node>,
        fourbetter: usize,
        tb: usize,
        c: [f64; NSEATS],
    ) -> usize {
        let fold_child = push(t, Node::Terminal { c, kind: TKind::Uncontested { winner: fourbetter } });
        let mut cc = c;
        cc[tb] = FOUR_BET;
        let call_child = push(
            t,
            Node::Terminal {
                c: cc,
                kind: TKind::Showdown { a: fourbetter, b: tb, realized: self.realization, ag: fourbetter },
            },
        );
        let mut cj = c;
        cj[tb] = JAM;
        let jam_child = self.build_faces_jam(t, fourbetter, tb, cj);
        push(
            t,
            Node::Decision {
                seat: tb,
                children: vec![fold_child, call_child, jam_child],
                labels: vec!["Fold", "Call", "Jam"],
                stack: JAM - c[tb],
            },
        )
    }

    /// 4better が jam に応答: fold / call(オールイン）。
    fn build_faces_jam(
        &self,
        t: &mut Vec<Node>,
        fourbetter: usize,
        tb: usize,
        c: [f64; NSEATS],
    ) -> usize {
        let fold_child = push(t, Node::Terminal { c, kind: TKind::Uncontested { winner: tb } });
        let mut cc = c;
        cc[fourbetter] = JAM;
        let call_child = push(
            t,
            Node::Terminal {
                c: cc,
                kind: TKind::Showdown { a: fourbetter, b: tb, realized: 1.0, ag: tb },
            },
        );
        push(
            t,
            Node::Decision {
                seat: fourbetter,
                children: vec![fold_child, call_child],
                labels: vec!["Fold", "Call"],
                stack: JAM - c[fourbetter],
            },
        )
    }

    // ---- CFR ----

    #[must_use]
    pub fn solve(&self, iterations: usize) -> SixMaxSolution {
        let (nodes, root, rfi_node) = self.build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                Node::Decision { children, .. } => Accum::new(self.n, children.len()),
                Node::Terminal { .. } => Accum::new(self.n, 0),
            })
            .collect();

        // 各席の初期到達 = 配札確率。
        let base_reach: Vec<Vec<f64>> = (0..NSEATS).map(|_| self.p.clone()).collect();
        for t in 1..=iterations {
            let w = t as f64;
            self.cfr(&nodes, &mut storage, root, &base_reach, w, true);
        }

        let avg: Vec<Vec<f64>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => acc.average_strategy(self.n),
                Node::Terminal { .. } => Vec::new(),
            })
            .collect();

        // RFI 抽出（open はアクション index 1）。
        let rfi: Vec<Vec<f64>> = (0..NSEATS)
            .map(|s| {
                if rfi_node[s] == usize::MAX {
                    vec![0.0; self.n]
                } else {
                    let node = rfi_node[s];
                    (0..self.n).map(|i| avg[node][i * 2 + 1]).collect()
                }
            })
            .collect();

        // ポストフロップ局面（HU ショーダウン終端）を平均戦略の到達伝播で収集。
        let mut collected: Vec<(Spot6, usize)> = Vec::new();
        self.collect_spots(&nodes, &avg, root, &base_reach, &mut collected);
        let mut spots = Vec::with_capacity(collected.len());
        let mut spot_nodes = Vec::with_capacity(collected.len());
        for (sp, nd) in collected {
            spots.push(sp);
            spot_nodes.push(nd);
        }

        SixMaxSolution {
            hands: self.hands.clone(),
            rfi,
            spots,
            nodes,
            avg,
            root,
            p: self.p.clone(),
            spot_nodes,
        }
    }

    /// 多人数 CFR+。`reach[seat][class]` を受け、各席の反実仮想値 `[seat][class]` を返す。
    fn cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        node: usize,
        reach: &[Vec<f64>],
        w: f64,
        update: bool,
    ) -> Vec<Vec<f64>> {
        match &nodes[node] {
            Node::Terminal { c, kind } => self.terminal_cfv(*c, *kind, reach),
            Node::Decision { seat, children, .. } => {
                let seat = *seat;
                let nact = children.len();
                let strat = storage[node].current_strategy(self.n);

                let mut child_cfv: Vec<Vec<Vec<f64>>> = Vec::with_capacity(nact);
                for a in 0..nact {
                    // acting 席の到達を strat[a] で割引いて再帰。
                    let mut r = reach.to_vec();
                    for i in 0..self.n {
                        r[seat][i] *= strat[i * nact + a];
                    }
                    child_cfv.push(self.cfr(nodes, storage, children[a], &r, w, update));
                }

                // node 値を各席ぶん合成。
                let mut node_cfv: Vec<Vec<f64>> = vec![vec![0.0; self.n]; NSEATS];
                for p in 0..NSEATS {
                    if p == seat {
                        for i in 0..self.n {
                            let mut v = 0.0;
                            for a in 0..nact {
                                v += strat[i * nact + a] * child_cfv[a][p][i];
                            }
                            node_cfv[p][i] = v;
                        }
                    } else {
                        for i in 0..self.n {
                            let mut v = 0.0;
                            for a in 0..nact {
                                v += child_cfv[a][p][i];
                            }
                            node_cfv[p][i] = v;
                        }
                    }
                }

                // acting 席の regret/平均戦略更新（CFR+・線形平均）。
                if update {
                    let acc = &mut storage[node];
                    for i in 0..self.n {
                        let base = i * nact;
                        for a in 0..nact {
                            let r = f64::from(acc.regret[base + a]) + child_cfv[a][seat][i]
                                - node_cfv[seat][i];
                            acc.regret[base + a] = r.max(0.0) as f32;
                            acc.strategy_sum[base + a] = (f64::from(acc.strategy_sum[base + a])
                                + w * reach[seat][i] * strat[base + a])
                                as f32;
                        }
                    }
                }
                node_cfv
            }
        }
    }

    /// 終端の各席 cfv。役依存は HU の2席のみ。他席（降り）は -拠出×他席質量積。
    fn terminal_cfv(&self, c: [f64; NSEATS], kind: TKind, reach: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let mass: [f64; NSEATS] = std::array::from_fn(|s| reach[s].iter().sum());
        let prod_except = |skip: &[usize]| -> f64 {
            (0..NSEATS)
                .filter(|s| !skip.contains(s))
                .map(|s| mass[s])
                .product()
        };

        let mut cfv = vec![vec![0.0; self.n]; NSEATS];
        match kind {
            TKind::Uncontested { winner } => {
                let pot: f64 = c.iter().sum();
                for p in 0..NSEATS {
                    let base = if p == winner { pot - c[winner] } else { -c[p] };
                    let m = prod_except(&[p]);
                    cfv[p].iter_mut().for_each(|x| *x = base * m);
                }
            }
            TKind::Showdown { a, b, realized, ag } => {
                let pot: f64 = c.iter().sum();
                let other_mass = prod_except(&[a, b]);
                // 実現補正（オールイン=拠出JAM はポストフロップ無しなので両edge=0）:
                //  ・IP_EDGE: 後で動く席（IP）の取り分 +（OOPは同額ペナルティ・zero-sum）。
                //  ・AGGRO_EDGE: 最後のレイザー（イニシアチブ）の取り分 +。
                let ip = if post_priority(a) > post_priority(b) { a } else { b };
                let allin = c[a].max(c[b]) >= JAM - 1e-6;
                let ipe = if allin { 0.0 } else { IP_EDGE };
                let age = if allin { 0.0 } else { AGGRO_EDGE };
                let share = |p: usize, eqp: f64| {
                    let ip_sign = if p == ip { 1.0 } else { -1.0 };
                    let ag_sign = if p == ag { 1.0 } else { -1.0 };
                    (0.5 + realized * (eqp - 0.5) + ip_sign * ipe + ag_sign * age).clamp(0.0, 1.0)
                };
                for i in 0..self.n {
                    let mut s = 0.0;
                    for (j, &rj) in reach[b].iter().enumerate() {
                        if rj != 0.0 {
                            s += rj * (share(a, self.eq(i, j)) * pot - c[a]);
                        }
                    }
                    cfv[a][i] = s * other_mass;
                }
                for j in 0..self.n {
                    let mut s = 0.0;
                    for (i, &ri) in reach[a].iter().enumerate() {
                        if ri != 0.0 {
                            s += ri * (share(b, self.eq(j, i)) * pot - c[b]);
                        }
                    }
                    cfv[b][j] = s * other_mass;
                }
                for p in 0..NSEATS {
                    if p == a || p == b {
                        continue;
                    }
                    let m = prod_except(&[p]);
                    cfv[p].iter_mut().for_each(|x| *x = -c[p] * m);
                }
            }
        }
        cfv
    }

    /// 平均戦略で到達を伝播し、HU ショーダウン（フロップを見る）終端を局面として収集。
    fn collect_spots(
        &self,
        nodes: &[Node],
        avg: &[Vec<f64>],
        node: usize,
        reach: &[Vec<f64>],
        out: &mut Vec<(Spot6, usize)>,
    ) {
        match &nodes[node] {
            Node::Terminal { c, kind } => {
                if let TKind::Showdown { a, b, .. } = *kind {
                    // フロップを見る局面のみ（オールイン＝拠出が JAM の終端は postflop なし）。
                    if c[a].max(c[b]) >= JAM - 1e-6 {
                        return;
                    }
                    let level = match c[a].max(c[b]) {
                        x if (x - OPEN).abs() < 1e-6 => "srp",
                        x if (x - THREE_BET).abs() < 1e-6 => "3bet",
                        x if (x - FOUR_BET).abs() < 1e-6 => "4bet",
                        _ => return,
                    };
                    // 各席のクラス到達頻度 = reach/p（配札条件付き）。
                    let freq = |s: usize| -> Vec<f64> {
                        (0..self.n)
                            .map(|i| if self.p[i] > 0.0 { (reach[s][i] / self.p[i]).clamp(0.0, 1.0) } else { 0.0 })
                            .collect()
                    };
                    let (oop_seat, ip_seat) = if post_priority(a) < post_priority(b) {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let pot: f64 = c.iter().sum();
                    let stack = JAM - c[a].max(c[b]);
                    out.push((
                        Spot6 {
                            oop_seat,
                            ip_seat,
                            level: level.to_string(),
                            pot,
                            stack,
                            oop: freq(oop_seat),
                            ip: freq(ip_seat),
                        },
                        node,
                    ));
                }
            }
            Node::Decision { seat, children, .. } => {
                let seat = *seat;
                let nact = children.len();
                let strat = &avg[node];
                for a in 0..nact {
                    let mut r = reach.to_vec();
                    for i in 0..self.n {
                        r[seat][i] *= strat[i * nact + a];
                    }
                    self.collect_spots(nodes, avg, children[a], &r, out);
                }
            }
        }
    }
}

impl SixMaxSolution {
    /// プリフロ・ツリーをアクション index 列 `line` で辿り、到達ノードのビューを返す。
    #[must_use]
    pub fn navigate(&self, line: &[usize]) -> Option<PfNodeView> {
        let n = self.p.len();
        let mut node = self.root;
        let mut reach: Vec<Vec<f64>> = (0..NSEATS).map(|_| self.p.clone()).collect();
        for &a in line {
            let Node::Decision { seat, children, .. } = &self.nodes[node] else {
                return None; // 終端は辿れない。
            };
            if a >= children.len() {
                return None;
            }
            let nact = children.len();
            let strat = &self.avg[node];
            for i in 0..n {
                reach[*seat][i] *= strat[i * nact + a];
            }
            node = children[a];
        }

        match &self.nodes[node] {
            Node::Decision { seat, children, labels, stack } => {
                let nact = children.len();
                let strat = &self.avg[node];
                let strategy: Vec<Vec<f64>> = (0..n)
                    .map(|i| (0..nact).map(|a| strat[i * nact + a]).collect())
                    .collect();
                let weight: Vec<f64> = (0..n)
                    .map(|i| if self.p[i] > 0.0 { (reach[*seat][i] / self.p[i]).clamp(0.0, 1.0) } else { 0.0 })
                    .collect();
                Some(PfNodeView {
                    kind: "decision".to_string(),
                    seat: Some(*seat),
                    stack: *stack,
                    actions: labels.iter().map(|s| (*s).to_string()).collect(),
                    strategy,
                    weight,
                    spot_id: None,
                    note: String::new(),
                })
            }
            Node::Terminal { c, kind } => match kind {
                TKind::Showdown { a, b, .. } if c[*a].max(c[*b]) < JAM - 1e-6 => {
                    let spot_id = self.spot_nodes.iter().position(|&nd| nd == node);
                    Some(PfNodeView {
                        kind: "flop".to_string(),
                        seat: None,
                        stack: 0.0,
                        actions: Vec::new(),
                        strategy: Vec::new(),
                        weight: Vec::new(),
                        spot_id,
                        note: String::new(),
                    })
                }
                TKind::Showdown { .. } => Some(end_view("オールイン（ポストフロップ無し）")),
                TKind::Uncontested { winner } => {
                    Some(end_view(&format!("{} がアンコンテステッドで獲得", SEAT_NAMES[*winner])))
                }
            },
        }
    }
}

fn push(t: &mut Vec<Node>, node: Node) -> usize {
    t.push(node);
    t.len() - 1
}

fn end_view(note: &str) -> PfNodeView {
    PfNodeView {
        kind: "end".to_string(),
        seat: None,
        stack: 0.0,
        actions: Vec::new(),
        strategy: Vec::new(),
        weight: Vec::new(),
        spot_id: None,
        note: note.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weighted_freq(hands: &[StartingHand], f: &[f64]) -> f64 {
        let tot: f64 = hands.iter().map(|h| f64::from(h.combos())).sum();
        hands
            .iter()
            .zip(f)
            .map(|(h, &x)| f64::from(h.combos()) * x)
            .sum::<f64>()
            / tot
    }

    #[test]
    #[ignore = "4betポラー化（ブロッカー）確認。明示実行"]
    fn pf6_4bet_polarization() {
        let sol = SixMaxPreflop::new(500, 1.0).solve(1500);
        let idx = |lbl: &str| sol.hands.iter().position(|h| h.to_string() == lbl).unwrap();
        let show = |title: &str, line: &[usize]| {
            let v = sol.navigate(line).unwrap();
            assert_eq!(v.kind, "decision");
            eprintln!("=== {title} — {:?} ===", v.actions);
            for h in ["AA", "KK", "QQ", "JJ", "TT", "AKs", "AKo", "AQs", "ATs", "A5s", "A4s", "A3s", "KQs", "76s"] {
                let i = idx(h);
                let s = &v.strategy[i];
                eprintln!(
                    "  {h:>4}: reach {:>3.0}% | fold {:.0}% call {:.0}% 4bet {:.0}%",
                    v.weight[i] * 100.0, s[0] * 100.0, s[1] * 100.0, s[2] * 100.0
                );
            }
        };
        // UTG open → HJ/CO fold → BTN 3bet → UTG faces 3bet。
        show("UTG vs BTN 3bet", &[1, 0, 0, 2]);
        // UTG/HJ/CO fold → BTN open → SB fold → BB 3bet → BTN faces 3bet（A5s 等が在レンジ）。
        show("BTN vs BB 3bet", &[0, 0, 0, 1, 0, 2]);
    }

    #[test]
    #[ignore = "3betブラフ確認。明示実行"]
    fn pf6_3bet_check() {
        let sol = SixMaxPreflop::new(500, 1.0).solve(1500);
        let idx = |lbl: &str| sol.hands.iter().position(|h| h.to_string() == lbl).unwrap();
        let show = |title: &str, line: &[usize]| {
            let v = sol.navigate(line).unwrap();
            assert_eq!(v.actions, vec!["Fold".to_string(), "Call".to_string(), "3bet".to_string()]);
            eprintln!("=== {title} ===");
            for h in ["AA", "KK", "QQ", "AKs", "AKo", "AQs", "ATs", "A5s", "A4s", "A2s", "KJs", "T9s", "76s", "65s"] {
                let i = idx(h);
                let s = &v.strategy[i];
                eprintln!(
                    "  {h:>4}: reach {:>3.0}% | fold {:.0}% call {:.0}% 3bet {:.0}%",
                    v.weight[i] * 100.0, s[0] * 100.0, s[1] * 100.0, s[2] * 100.0
                );
            }
        };
        // BTN open → SB fold → BB faces open（fold/call/3bet）。
        show("BB vs BTN open", &[0, 0, 0, 1, 0]);
        // BTN open → SB faces open。
        show("SB vs BTN open", &[0, 0, 0, 1]);
    }

    #[test]
    #[ignore = "プリフロ・ナビゲーション確認。明示実行"]
    fn pf6_navigate_smoke() {
        let sol = SixMaxPreflop::new(400, 1.0).solve(800);
        // ルート = UTG の決定。
        let root = sol.navigate(&[]).unwrap();
        assert_eq!(root.kind, "decision");
        assert_eq!(root.seat, Some(0));
        assert_eq!(root.actions, vec!["Fold".to_string(), "Raise 2.5".to_string()]);
        assert_eq!(root.strategy.len(), sol.hands.len());
        // UTG fold(0) → HJ の決定。
        let hj = sol.navigate(&[0]).unwrap();
        assert_eq!(hj.seat, Some(1));
        // 全員 fold（5回 fold: UTG,HJ,CO,BTN）→ SB の決定。
        let sb = sol.navigate(&[0, 0, 0, 0]).unwrap();
        assert_eq!(sb.seat, Some(SB));
        // BTN open(1) してから SB fold(0)・BB ... を辿る。BTN open は line [0,0,0,1]。
        let after_btn_open = sol.navigate(&[0, 0, 0, 1]).unwrap();
        assert_eq!(after_btn_open.kind, "decision");
        assert_eq!(after_btn_open.seat, Some(SB)); // SB が応答（fold/3bet）。
        // BTN open → SB fold → BB call(=index1) → flop（BB vs BTN SRP）。
        let to_flop = sol.navigate(&[0, 0, 0, 1, 0, 1]).unwrap();
        eprintln!("kind={} spot_id={:?}", to_flop.kind, to_flop.spot_id);
        assert_eq!(to_flop.kind, "flop");
        assert!(to_flop.spot_id.is_some());
        // 全員 fold → SB fold → BB がアンコンテステッド（end）。
        let allfold = sol.navigate(&[0, 0, 0, 0, 0]).unwrap();
        assert_eq!(allfold.kind, "end");
        eprintln!("pf6_navigate_smoke OK");
    }

    #[test]
    #[ignore = "6max プリフロ収束・健全性。明示実行（~数十秒）"]
    fn six_max_rfi_sane() {
        let pre = SixMaxPreflop::new(800, 1.0);
        let sol = pre.solve(2500);
        let rfi: Vec<f64> = (0..NSEATS)
            .map(|s| weighted_freq(&sol.hands, &sol.rfi[s]))
            .collect();
        for s in 0..NSEATS {
            eprintln!("RFI {:>3}: {:.1}%", SEAT_NAMES[s], rfi[s] * 100.0);
        }
        eprintln!("spots collected: {}", sol.spots.len());
        for sp in &sol.spots {
            let oopf = weighted_freq(&sol.hands, &sp.oop);
            let ipf = weighted_freq(&sol.hands, &sp.ip);
            eprintln!(
                "  {} {} vs {}: pot={:.1} stack={:.1} oop={:.1}% ip={:.1}%",
                sp.level, SEAT_NAMES[sp.oop_seat], SEAT_NAMES[sp.ip_seat], sp.pot, sp.stack,
                oopf * 100.0, ipf * 100.0
            );
        }
        // 健全性: 非ブラインドは後ろほど RFI が広い（UTG < HJ < CO < BTN）。主要な正しさ信号。
        // SB は postflop OOP（vs BB）で IP_EDGE のペナルティを受け＋limp 無しのため別枠。
        assert!(rfi[0] < rfi[1], "UTG({:.3}) < HJ({:.3})", rfi[0], rfi[1]);
        assert!(rfi[1] < rfi[2], "HJ({:.3}) < CO({:.3})", rfi[1], rfi[2]);
        assert!(rfi[2] < rfi[3], "CO({:.3}) < BTN({:.3})", rfi[2], rfi[3]);
        assert_eq!(rfi[BB], 0.0, "BB never opens (responds only)");
        // 帯（実戦寄り：cold-call 許容＋OOP実現ペナルティで広がる）。
        assert!(rfi[0] > 0.08 && rfi[0] < 0.30, "UTG RFI {:.3} out of band", rfi[0]);
        assert!(rfi[3] > 0.30 && rfi[3] < 0.70, "BTN RFI {:.3} out of band", rfi[3]);
        // 各クラス頻度は 0..1。
        for s in 0..NSEATS {
            for &x in &sol.rfi[s] {
                assert!((0.0..=1.0).contains(&x), "freq out of [0,1]");
            }
        }
        // 局面が collected されている（SRP/3bet/4bet）。
        assert!(sol.spots.len() >= 20, "expected many HU spots, got {}", sol.spots.len());
    }
}
