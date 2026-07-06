//! プリフロ・エンジン（第一歩：HU プッシュ/フォールド）。
//!
//! プリフロ接続の土台。ここでは最小の検証可能スライスとして **HU ジャム/フォールド**を解く：
//! SB がジャム or フォールド、ジャムに対し BB がコール or フォールド。終端はオールイン
//! エクイティ（全ボード走査の Monte Carlo）＋ブラインド授受。169 ハンドクラス上の CFR+。
//!
//! これでプリフロ CFR ＋ エクイティ終端を、収束（exploitability→0）と既知の健全性
//! （AA は常にジャム、弱ハンドほどジャム率↓ 等）で検証する。100bb のフルツリー
//! （オープン/3bet/4bet/5bet）と「フロップを見る」終端への postflop EV 接続は次段。

#![allow(clippy::cast_precision_loss)]
#![allow(clippy::many_single_char_names)]
// インデックス変換は値域が小さく安全、コンボ添字ループは数学的に明快なため許可。
#![allow(clippy::cast_possible_truncation, clippy::needless_range_loop)]
// ツリー構築の sb_v3/bb_v4 等は文脈上明快なため類似名 lint を許可。
#![allow(clippy::similar_names)]

use crate::card::{Card, Suit};
use crate::eval::evaluate;
use crate::hand::{HandClass, StartingHand};
use crate::vcfr::Accum;

/// 決定的 xorshift64 乱数（MC 用、再現性のため）。
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

/// スターティングハンドの全コンボ（具体2枚）を返す。
fn combos_of(h: StartingHand) -> Vec<[Card; 2]> {
    let (hi, lo) = (h.high(), h.low());
    let mut out = Vec::new();
    match h.class() {
        HandClass::Pair => {
            for s1 in 0..4u8 {
                for s2 in (s1 + 1)..4u8 {
                    out.push([
                        Card::new(hi, Suit::from_index(s1).unwrap()),
                        Card::new(hi, Suit::from_index(s2).unwrap()),
                    ]);
                }
            }
        }
        HandClass::Suited => {
            for s in 0..4u8 {
                let suit = Suit::from_index(s).unwrap();
                out.push([Card::new(hi, suit), Card::new(lo, suit)]);
            }
        }
        HandClass::Offsuit => {
            for s1 in 0..4u8 {
                for s2 in 0..4u8 {
                    if s1 != s2 {
                        out.push([
                            Card::new(hi, Suit::from_index(s1).unwrap()),
                            Card::new(lo, Suit::from_index(s2).unwrap()),
                        ]);
                    }
                }
            }
        }
    }
    out
}

fn mask2(h: [Card; 2]) -> u64 {
    (1u64 << h[0].index()) | (1u64 << h[1].index())
}

/// SB(i) 対 BB(j) のオールインエクイティ（MC、全ボード走査の近似）。win + tie/2。
fn equity_mc(ci: &[[Card; 2]], cj: &[[Card; 2]], rng: &mut Rng, samples: usize) -> f64 {
    let mut win = 0.0;
    let mut tie = 0.0;
    let mut total = 0.0;
    for _ in 0..samples {
        let hi = ci[rng.below(ci.len())];
        let hi_mask = mask2(hi);
        // 衝突しない BB コンボを選ぶ（rejection、上限つき）。
        let mut hj = cj[rng.below(cj.len())];
        let mut tries = 0;
        while mask2(hj) & hi_mask != 0 {
            hj = cj[rng.below(cj.len())];
            tries += 1;
            if tries > 200 {
                break;
            }
        }
        if mask2(hj) & hi_mask != 0 {
            continue;
        }
        // ボード5枚をサンプル。
        let mut used = hi_mask | mask2(hj);
        let mut board = [hi[0]; 5];
        let mut k = 0;
        while k < 5 {
            let c = rng.below(52);
            if used & (1u64 << c) == 0 {
                used |= 1u64 << c;
                board[k] = Card::from_index(c as u8).unwrap();
                k += 1;
            }
        }
        let si = evaluate(&[
            hi[0], hi[1], board[0], board[1], board[2], board[3], board[4],
        ]);
        let sj = evaluate(&[
            hj[0], hj[1], board[0], board[1], board[2], board[3], board[4],
        ]);
        match si.cmp(&sj) {
            std::cmp::Ordering::Greater => win += 1.0,
            std::cmp::Ordering::Equal => tie += 1.0,
            std::cmp::Ordering::Less => {}
        }
        total += 1.0;
    }
    if total == 0.0 {
        0.5
    } else {
        (win + tie / 2.0) / total
    }
}

/// HU プッシュ/フォールドのスポット（169 クラス）。エクイティはスタック非依存なので
/// 一度構築すれば複数スタックを [`PushFold::solve`] で解ける。
#[derive(Debug)]
pub struct PushFold {
    hands: Vec<StartingHand>,
    /// クラス配札確率（コンボ数 / 1326）。
    p: Vec<f64>,
    /// SB(i) 対 BB(j) のオールインエクイティ（169*169 平坦）。
    equity: Vec<f64>,
    n: usize,
}

/// プッシュ/フォールドの解。
#[derive(Debug)]
pub struct PushFoldSolution {
    pub hands: Vec<StartingHand>,
    /// クラスごとの SB ジャム頻度。
    pub jam: Vec<f64>,
    /// クラスごとの BB コール頻度（ジャムに対して）。
    pub call: Vec<f64>,
    /// SB の期待利得（bb）。
    pub game_value: f64,
    /// exploitability（bb）。
    pub exploitability: f64,
}

impl PushFoldSolution {
    /// 指定ハンドのインデックス。
    #[must_use]
    pub fn index_of(&self, hand: StartingHand) -> Option<usize> {
        self.hands.iter().position(|&h| h == hand)
    }
    /// レンジ全体の SB ジャム頻度（配札加重）。
    #[must_use]
    pub fn jam_frequency(&self) -> f64 {
        let combos: f64 = self.hands.iter().map(|h| f64::from(h.combos())).sum();
        self.hands
            .iter()
            .zip(&self.jam)
            .map(|(h, &j)| f64::from(h.combos()) * j)
            .sum::<f64>()
            / combos
    }
}

/// 169 クラスのオールインエクイティ行列を MC で構築する（スタック非依存）。
/// 返り値: (ハンド, クラス配札確率, 169*169 平坦エクイティ[i vs j]）。
#[must_use]
pub(crate) fn equity_matrix(samples: usize) -> (Vec<StartingHand>, Vec<f64>, Vec<f64>) {
    let hands = StartingHand::all();
    let n = hands.len();
    let p: Vec<f64> = hands
        .iter()
        .map(|h| f64::from(h.combos()) / 1326.0)
        .collect();
    let combos: Vec<Vec<[Card; 2]>> = hands.iter().map(|&h| combos_of(h)).collect();

    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut equity = vec![0.5; n * n];
    for i in 0..n {
        for j in i..n {
            let e = if i == j {
                0.5
            } else {
                equity_mc(&combos[i], &combos[j], &mut rng, samples)
            };
            equity[i * n + j] = e;
            equity[j * n + i] = 1.0 - e; // win/tie 対称
        }
    }
    (hands, p, equity)
}

impl PushFold {
    /// MC エクイティ行列を構築する（`samples` はペアあたりのサンプル数）。スタック非依存。
    #[must_use]
    pub fn new(samples: usize) -> Self {
        let (hands, p, equity) = equity_matrix(samples);
        let n = hands.len();
        Self {
            hands,
            p,
            equity,
            n,
        }
    }

    fn eq(&self, i: usize, j: usize) -> f64 {
        self.equity[i * self.n + j]
    }

    /// 実効スタック `stack`（bb）の HU プッシュ/フォールドを CFR+ で解く。
    #[must_use]
    pub fn solve(&self, stack: f64, iterations: usize) -> PushFoldSolution {
        let n = self.n;
        let mut jr = vec![[0.0f64; 2]; n]; // SB regret [fold, jam]
        let mut cr = vec![[0.0f64; 2]; n]; // BB regret [fold, call]
        let mut jss = vec![[0.0f64; 2]; n]; // SB strategy sum
        let mut css = vec![[0.0f64; 2]; n]; // BB strategy sum

        for t in 1..=iterations {
            let w = t as f64;
            let jam: Vec<f64> = (0..n).map(|i| action_prob(jr[i])).collect();
            let call: Vec<f64> = (0..n).map(|j| action_prob(cr[j])).collect();

            // SB: ジャム or フォールド。
            for i in 0..n {
                let mut jamev = 0.0;
                for j in 0..n {
                    let e = self.eq(i, j);
                    jamev +=
                        self.p[j] * (call[j] * (2.0 * e - 1.0) * stack + (1.0 - call[j]) * 1.0);
                }
                let foldev = -0.5;
                let node = jam[i] * jamev + (1.0 - jam[i]) * foldev;
                jr[i][1] = (jr[i][1] + self.p[i] * (jamev - node)).max(0.0);
                jr[i][0] = (jr[i][0] + self.p[i] * (foldev - node)).max(0.0);
                jss[i][1] += w * self.p[i] * jam[i];
                jss[i][0] += w * self.p[i] * (1.0 - jam[i]);
            }
            // BB: コール or フォールド（ジャムに直面）。利得は BB 視点。
            for j in 0..n {
                let mut callev = 0.0;
                let mut foldev = 0.0;
                for i in 0..n {
                    let m = self.p[i] * jam[i];
                    let e = self.eq(i, j);
                    callev += m * (1.0 - 2.0 * e) * stack;
                    foldev += -m;
                }
                let node = call[j] * callev + (1.0 - call[j]) * foldev;
                cr[j][1] = (cr[j][1] + self.p[j] * (callev - node)).max(0.0);
                cr[j][0] = (cr[j][0] + self.p[j] * (foldev - node)).max(0.0);
                css[j][1] += w * self.p[j] * call[j];
                css[j][0] += w * self.p[j] * (1.0 - call[j]);
            }
        }

        let jam: Vec<f64> = (0..n).map(|i| avg_prob(jss[i])).collect();
        let call: Vec<f64> = (0..n).map(|j| avg_prob(css[j])).collect();

        // ゲーム価値（SB）と exploitability。
        let mut sb_value = 0.0;
        let mut sb_br = 0.0;
        for i in 0..n {
            let mut jamev = 0.0;
            for j in 0..n {
                let e = self.eq(i, j);
                jamev += self.p[j] * (call[j] * (2.0 * e - 1.0) * stack + (1.0 - call[j]));
            }
            sb_value += self.p[i] * (jam[i] * jamev + (1.0 - jam[i]) * (-0.5));
            sb_br += self.p[i] * jamev.max(-0.5);
        }
        let mut bb_value = 0.0;
        let mut bb_br = 0.0;
        for j in 0..n {
            let mut callev = 0.0;
            let mut foldev = 0.0;
            for i in 0..n {
                let m = self.p[i] * jam[i];
                let e = self.eq(i, j);
                callev += m * (1.0 - 2.0 * e) * stack;
                foldev += -m;
            }
            bb_value += self.p[j] * (call[j] * callev + (1.0 - call[j]) * foldev);
            bb_br += self.p[j] * callev.max(foldev);
        }
        let exploitability = f64::midpoint(sb_br - sb_value, bb_br - bb_value);

        PushFoldSolution {
            hands: self.hands.clone(),
            jam,
            call,
            game_value: sb_value,
            exploitability,
        }
    }
}

// ===== 100bb HU フルツリー（fold/open/call/3bet/4bet/5bet）=====

/// プリフロ・ツリーのノード。`c` は [SB, BB] の総拠出（bb）。
#[derive(Debug)]
enum PNode {
    /// `folder` が降りた。
    Fold {
        folder: usize,
        c: [f64; 2],
    },
    /// オールイン対決（エクイティ実現 100%）。
    AllIn {
        c: [f64; 2],
    },
    /// フロップへ（**差し替え可能終端**）。暫定はエクイティ実現 `realization`。
    SeeFlop {
        c: [f64; 2],
    },
    Decision {
        player: usize,
        children: Vec<usize>,
    },
}

fn ppush(nodes: &mut Vec<PNode>, node: PNode) -> usize {
    nodes.push(node);
    nodes.len() - 1
}

/// 100bb HU（SB=IP / BB=OOP）のプリフロ・スポット。
///
/// ベットサイズ：open 2.5、3bet=BB(OOP) 4×=10、4bet=SB(IP) 3×=30、5bet=BB(OOP) 4×→
/// SPR≤1 commit で all-in(100)。終端 `SeeFlop` は暫定でエクイティ実現（後で postflop EV へ差し替え）。
#[derive(Debug)]
pub struct HuPreflop {
    hands: Vec<StartingHand>,
    p: Vec<f64>,
    equity: Vec<f64>,
    n: usize,
    /// `SeeFlop` のエクイティ実現係数（暫定リーフ。1.0＝そのまま走り切る）。
    realization: f64,
}

/// HU プリフロの解。
#[derive(Debug)]
pub struct HuPreflopSolution {
    pub hands: Vec<StartingHand>,
    /// クラスごとの SB オープン頻度（ルート）。
    pub sb_open: Vec<f64>,
    /// クラスごとの SB リンプ（コール）頻度（ルート）。
    pub sb_limp: Vec<f64>,
    /// クラスごとの BB コール頻度（オープンに直面）。
    pub bb_call: Vec<f64>,
    /// クラスごとの BB 3bet 頻度（オープンに直面）。
    pub bb_3bet: Vec<f64>,
    /// 3bet に直面した SB のコール頻度（条件付き）。3betポットの SB 到達 = sb_open × これ。
    pub sb_call_3bet: Vec<f64>,
    /// 3bet に直面した SB の 4bet 頻度（条件付き）。4betポットの SB 到達 = sb_open × これ。
    pub sb_4bet: Vec<f64>,
    /// 4bet に直面した BB のコール頻度（条件付き）。4betポットの BB 到達 = bb_3bet × これ。
    pub bb_call_4bet: Vec<f64>,
    /// SB の期待利得（bb）。
    pub game_value: f64,
    /// exploitability（bb）。
    pub exploitability: f64,
}

impl HuPreflopSolution {
    /// 指定ハンドのインデックス。
    #[must_use]
    pub fn index_of(&self, hand: StartingHand) -> Option<usize> {
        self.hands.iter().position(|&h| h == hand)
    }
    /// 配札加重の SB オープン頻度。
    #[must_use]
    pub fn open_frequency(&self) -> f64 {
        let tot: f64 = self.hands.iter().map(|h| f64::from(h.combos())).sum();
        self.hands
            .iter()
            .zip(&self.sb_open)
            .map(|(h, &o)| f64::from(h.combos()) * o)
            .sum::<f64>()
            / tot
    }

    /// ポストフロップ局面の仕様 (pot, 残スタック, OOP=BB クラス到達率, IP=SB クラス到達率)。
    /// `scenario`: "srp" | "3bet" | "4bet"。5bet はプリフロ all-in なのでポストフロなし。
    #[must_use]
    pub fn postflop_scenario(&self, scenario: &str) -> Option<(f64, f64, Vec<f64>, Vec<f64>)> {
        let mul = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).collect::<Vec<f64>>();
        match scenario {
            // open 2.5 → call。pot 5、残 97.5。
            "srp" => Some((5.0, 97.5, self.bb_call.clone(), self.sb_open.clone())),
            // open → 3bet 10 → call。pot 20、残 90。SB 到達 = open×call_vs_3bet。
            "3bet" => Some((
                20.0,
                90.0,
                self.bb_3bet.clone(),
                mul(&self.sb_open, &self.sb_call_3bet),
            )),
            // open → 3bet → 4bet 30 → call。pot 60、残 70。
            "4bet" => Some((
                60.0,
                70.0,
                mul(&self.bb_3bet, &self.bb_call_4bet),
                mul(&self.sb_open, &self.sb_4bet),
            )),
            _ => None,
        }
    }
}

impl HuPreflop {
    /// MC エクイティ行列を構築。`realization` は `SeeFlop` の暫定実現係数（1.0 で走り切り）。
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

    fn build_tree() -> (Vec<PNode>, usize) {
        let mut t = Vec::new();
        // 深い順（子を先に push）。c=[SB,BB] 総拠出。
        let sb_fold_v5 = ppush(
            &mut t,
            PNode::Fold {
                folder: 0,
                c: [30.0, 100.0],
            },
        );
        let allin = ppush(&mut t, PNode::AllIn { c: [100.0, 100.0] });
        let sb_v5 = ppush(
            &mut t,
            PNode::Decision {
                player: 0,
                children: vec![sb_fold_v5, allin],
            },
        );

        let bb_fold_v4 = ppush(
            &mut t,
            PNode::Fold {
                folder: 1,
                c: [30.0, 10.0],
            },
        );
        let see_4bp = ppush(&mut t, PNode::SeeFlop { c: [30.0, 30.0] });
        let bb_v4 = ppush(
            &mut t,
            PNode::Decision {
                player: 1,
                children: vec![bb_fold_v4, see_4bp, sb_v5],
            },
        );

        let sb_fold_v3 = ppush(
            &mut t,
            PNode::Fold {
                folder: 0,
                c: [2.5, 10.0],
            },
        );
        let see_3bp = ppush(&mut t, PNode::SeeFlop { c: [10.0, 10.0] });
        let sb_v3 = ppush(
            &mut t,
            PNode::Decision {
                player: 0,
                children: vec![sb_fold_v3, see_3bp, bb_v4],
            },
        );

        let bb_fold_vo = ppush(
            &mut t,
            PNode::Fold {
                folder: 1,
                c: [2.5, 1.0],
            },
        );
        let see_srp = ppush(&mut t, PNode::SeeFlop { c: [2.5, 2.5] });
        let bb_vo = ppush(
            &mut t,
            PNode::Decision {
                player: 1,
                children: vec![bb_fold_vo, see_srp, sb_v3],
            },
        );

        // ===== リンプ枝（SB が 1bb にコンプリート）=====
        // BB のアイソレイト額は OOP×4＝4bb（リンプ=1bb への相対）。以降は IP×3 の 3bet→commit。
        let allin_limp = ppush(&mut t, PNode::AllIn { c: [100.0, 100.0] });
        let bb_vjam_fold = ppush(
            &mut t,
            PNode::Fold {
                folder: 1,
                c: [100.0, 4.0],
            },
        );
        // SB がアイソに 3bet（IP×3＝12）した後、BB は SPR≤1 で commit→オールイン。
        let bb_vjam = ppush(
            &mut t,
            PNode::Decision {
                player: 1,
                children: vec![bb_vjam_fold, allin_limp],
            },
        );
        let sb_viso_fold = ppush(
            &mut t,
            PNode::Fold {
                folder: 0,
                c: [1.0, 4.0],
            },
        );
        let see_iso = ppush(&mut t, PNode::SeeFlop { c: [4.0, 4.0] });
        // SB がアイソに直面：fold / call / 3bet(12→commit)。
        let sb_viso = ppush(
            &mut t,
            PNode::Decision {
                player: 0,
                children: vec![sb_viso_fold, see_iso, bb_vjam],
            },
        );
        let see_limp = ppush(&mut t, PNode::SeeFlop { c: [1.0, 1.0] });
        // BB がリンプに直面：check（リンプポットへ）/ raise（アイソ 4bb）。
        let bb_vlimp = ppush(
            &mut t,
            PNode::Decision {
                player: 1,
                children: vec![see_limp, sb_viso],
            },
        );

        let sb_fold = ppush(
            &mut t,
            PNode::Fold {
                folder: 0,
                c: [0.5, 1.0],
            },
        );
        // ルート SB：fold / limp / open。
        let root = ppush(
            &mut t,
            PNode::Decision {
                player: 0,
                children: vec![sb_fold, bb_vlimp, bb_vo],
            },
        );
        (t, root)
    }

    /// CFR+（alternating）で解く。
    #[must_use]
    pub fn solve(&self, iterations: usize) -> HuPreflopSolution {
        let (nodes, root) = Self::build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                PNode::Decision { children, .. } => Accum::new(self.n, children.len()),
                _ => Accum::new(self.n, 0),
            })
            .collect();

        for t in 1..=iterations {
            let w = t as f64;
            self.cfr(&nodes, &mut storage, root, &self.p, &self.p, 0, w);
            self.cfr(&nodes, &mut storage, root, &self.p, &self.p, 1, w);
        }

        let avg: Vec<Vec<f64>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                PNode::Decision { .. } => acc.average_strategy(self.n),
                _ => Vec::new(),
            })
            .collect();

        // ツリー: root[fold,limp,open] → bb_vo[fold,call,3bet] → sb_v3[fold,call,4bet]
        //         → bb_v4[fold,call,5bet]。各意思決定の条件付き頻度を抽出。
        let children_of = |node: usize, k: usize| match &nodes[node] {
            PNode::Decision { children, .. } => children[k],
            _ => unreachable!(),
        };
        let bb_vo = children_of(root, 2); // open に直面した BB
        let sb_v3 = children_of(bb_vo, 2); // 3bet に直面した SB
        let bb_v4 = children_of(sb_v3, 2); // 4bet に直面した BB

        let sb_limp: Vec<f64> = (0..self.n).map(|i| avg[root][i * 3 + 1]).collect();
        let sb_open: Vec<f64> = (0..self.n).map(|i| avg[root][i * 3 + 2]).collect();
        let bb_call: Vec<f64> = (0..self.n).map(|i| avg[bb_vo][i * 3 + 1]).collect();
        let bb_3bet: Vec<f64> = (0..self.n).map(|i| avg[bb_vo][i * 3 + 2]).collect();
        // 条件付き：3bet に直面した SB の call/4bet、4bet に直面した BB の call。
        let sb_call_3bet: Vec<f64> = (0..self.n).map(|i| avg[sb_v3][i * 3 + 1]).collect();
        let sb_4bet: Vec<f64> = (0..self.n).map(|i| avg[sb_v3][i * 3 + 2]).collect();
        let bb_call_4bet: Vec<f64> = (0..self.n).map(|i| avg[bb_v4][i * 3 + 1]).collect();

        let (cfv_sb, cfv_bb) = self.eval_avg(&nodes, &avg, root, &self.p, &self.p);
        let ev_sb = dot(&self.p, &cfv_sb);
        let ev_bb = dot(&self.p, &cfv_bb);
        let br_sb = dot(&self.p, &self.br_cfv(&nodes, &avg, 0, root, &self.p));
        let br_bb = dot(&self.p, &self.br_cfv(&nodes, &avg, 1, root, &self.p));

        HuPreflopSolution {
            hands: self.hands.clone(),
            sb_open,
            sb_limp,
            bb_call,
            bb_3bet,
            sb_call_3bet,
            sb_4bet,
            bb_call_4bet,
            game_value: ev_sb,
            exploitability: f64::midpoint(br_sb - ev_sb, br_bb - ev_bb),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cfr(
        &self,
        nodes: &[PNode],
        storage: &mut [Accum],
        node: usize,
        reach_sb: &[f64],
        reach_bb: &[f64],
        update_player: usize,
        w: f64,
    ) -> (Vec<f64>, Vec<f64>) {
        let PNode::Decision { player, children } = &nodes[node] else {
            return (
                self.terminal(&nodes[node], 0, reach_bb),
                self.terminal(&nodes[node], 1, reach_sb),
            );
        };
        let player = *player;
        let nact = children.len();
        let strat = storage[node].current_strategy(self.n);
        let acting = if player == 0 { reach_sb } else { reach_bb };

        let mut per_action = Vec::with_capacity(nact);
        let mut opp_cfv = vec![0.0; self.n];
        let mut ra = vec![0.0; self.n];
        for a in 0..nact {
            ra.copy_from_slice(acting);
            for c in 0..self.n {
                ra[c] *= strat[c * nact + a];
            }
            let (sv, bv) = if player == 0 {
                self.cfr(nodes, storage, children[a], &ra, reach_bb, update_player, w)
            } else {
                self.cfr(nodes, storage, children[a], reach_sb, &ra, update_player, w)
            };
            if player == 0 {
                for c in 0..self.n {
                    opp_cfv[c] += bv[c];
                }
                per_action.push(sv);
            } else {
                for c in 0..self.n {
                    opp_cfv[c] += sv[c];
                }
                per_action.push(bv);
            }
        }
        let mut node_acting = vec![0.0; self.n];
        for a in 0..nact {
            for c in 0..self.n {
                node_acting[c] += strat[c * nact + a] * per_action[a][c];
            }
        }
        if player == update_player {
            let acc = &mut storage[node];
            for c in 0..self.n {
                let base = c * nact;
                for a in 0..nact {
                    // f32 ストレージ（CFR+）：f64 で計算してから格納。
                    acc.regret[base + a] = (f64::from(acc.regret[base + a]) + per_action[a][c]
                        - node_acting[c])
                        .max(0.0) as f32;
                    acc.strategy_sum[base + a] = (f64::from(acc.strategy_sum[base + a])
                        + w * acting[c] * strat[base + a])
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

    fn eval_avg(
        &self,
        nodes: &[PNode],
        avg: &[Vec<f64>],
        node: usize,
        reach_sb: &[f64],
        reach_bb: &[f64],
    ) -> (Vec<f64>, Vec<f64>) {
        let PNode::Decision { player, children } = &nodes[node] else {
            return (
                self.terminal(&nodes[node], 0, reach_bb),
                self.terminal(&nodes[node], 1, reach_sb),
            );
        };
        let player = *player;
        let nact = children.len();
        let strat = &avg[node];
        let acting = if player == 0 { reach_sb } else { reach_bb };
        let mut per_action = Vec::with_capacity(nact);
        let mut opp_cfv = vec![0.0; self.n];
        let mut ra = vec![0.0; self.n];
        for a in 0..nact {
            ra.copy_from_slice(acting);
            for c in 0..self.n {
                ra[c] *= strat[c * nact + a];
            }
            let (sv, bv) = if player == 0 {
                self.eval_avg(nodes, avg, children[a], &ra, reach_bb)
            } else {
                self.eval_avg(nodes, avg, children[a], reach_sb, &ra)
            };
            if player == 0 {
                for c in 0..self.n {
                    opp_cfv[c] += bv[c];
                }
                per_action.push(sv);
            } else {
                for c in 0..self.n {
                    opp_cfv[c] += sv[c];
                }
                per_action.push(bv);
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

    fn br_cfv(
        &self,
        nodes: &[PNode],
        avg: &[Vec<f64>],
        br: usize,
        node: usize,
        opp_reach: &[f64],
    ) -> Vec<f64> {
        let PNode::Decision { player, children } = &nodes[node] else {
            return self.terminal(&nodes[node], br, opp_reach);
        };
        if *player == br {
            let mut best = vec![f64::NEG_INFINITY; self.n];
            for &ch in children {
                let cv = self.br_cfv(nodes, avg, br, ch, opp_reach);
                for c in 0..self.n {
                    if cv[c] > best[c] {
                        best[c] = cv[c];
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
                let cv = self.br_cfv(nodes, avg, br, children[a], &r);
                for c in 0..self.n {
                    total[c] += cv[c];
                }
            }
            total
        }
    }

    /// 終端の cfv（`player` 視点、`i`=自分のクラス、`j`=相手のクラス）。
    fn terminal(&self, node: &PNode, player: usize, opp_reach: &[f64]) -> Vec<f64> {
        let mut cfv = vec![0.0; self.n];
        match node {
            PNode::Fold { folder, c } => {
                let u = if *folder == player {
                    -c[player]
                } else {
                    c[1 - player]
                };
                let tot: f64 = opp_reach.iter().sum();
                cfv.fill(u * tot);
            }
            PNode::AllIn { c } | PNode::SeeFlop { c } => {
                let r = if matches!(node, PNode::AllIn { .. }) {
                    1.0
                } else {
                    self.realization
                };
                let pot = c[0] + c[1];
                let mine = c[player];
                for i in 0..self.n {
                    let mut s = 0.0;
                    for (j, &rj) in opp_reach.iter().enumerate() {
                        if rj == 0.0 {
                            continue;
                        }
                        let realized = 0.5 + r * (self.eq(i, j) - 0.5);
                        s += rj * (realized * pot - mine);
                    }
                    cfv[i] = s;
                }
            }
            PNode::Decision { .. } => unreachable!(),
        }
        cfv
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// regret matching（行動1=ジャム/コール の確率）。
fn action_prob(r: [f64; 2]) -> f64 {
    let p0 = r[0].max(0.0);
    let p1 = r[1].max(0.0);
    let s = p0 + p1;
    if s > 0.0 { p1 / s } else { 0.5 }
}

/// 累積戦略から平均（行動1の確率）。
fn avg_prob(s: [f64; 2]) -> f64 {
    let sum = s[0] + s[1];
    if sum > 0.0 { s[1] / sum } else { 0.5 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(sol: &HuPreflopSolution, label: &str) -> usize {
        sol.hands
            .iter()
            .position(|h| h.to_string() == label)
            .unwrap_or_else(|| panic!("hand {label} not found"))
    }

    #[test]
    fn hu_tree_with_limp_converges_and_is_sane() {
        // limp 枝を含む拡張ツリーが均衡へ収束し、各 SB アクション確率が正規化されること。
        let hu = HuPreflop::new(600, 1.0);
        let sol = hu.solve(2000);

        assert!(
            sol.exploitability < 0.05,
            "exploitability too high: {}",
            sol.exploitability
        );

        // SB の fold/limp/open は確率なので各クラスで合計 ≤ 1。
        for i in 0..sol.hands.len() {
            let s = sol.sb_limp[i] + sol.sb_open[i];
            assert!(s <= 1.0 + 1e-6, "sb actions exceed 1 at {i}: {s}");
            let b = sol.bb_call[i] + sol.bb_3bet[i];
            assert!(b <= 1.0 + 1e-6, "bb actions exceed 1 at {i}: {b}");
        }

        // 健全性：AA は降りない（open か limp でほぼ必ず参加）。
        let aa = idx(&sol, "AA");
        assert!(
            sol.sb_open[aa] + sol.sb_limp[aa] > 0.95,
            "AA should not fold: open={} limp={}",
            sol.sb_open[aa],
            sol.sb_limp[aa]
        );
        // AA はオープンにほぼ必ず 3bet（バリュー）。
        assert!(sol.bb_3bet[aa] > 0.8, "AA bb_3bet={}", sol.bb_3bet[aa]);
    }
}
