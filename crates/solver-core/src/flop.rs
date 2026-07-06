//! flop サブゲームソルバー（flop+turn+river を1つの vectorized CFR として解く）。
//!
//! 構造：flop betting → **チャンス（ターン配布）** → turn betting → **チャンス（リバー配布）**
//! → river betting → showdown。2段のチャンス層でターン/リバーの全ランナウトを内包し、
//! 後退帰納が自動で効く。
//!
//! チャンス正規化：ターン配布は 1/45（= 52−3−2−2）、リバー配布は 1/44（= 52−3−1−2−2）。
//! 並列化はトップのチャンス（ターン49通り）で行い、内側のリバーチャンスは各スレッド内で逐次。
//!
//! ベットサイズ・ショーダウンは [`crate::betting`] / [`crate::showdown`] を共有。
//! 同型（ランナウト圧縮）は別段で上に載せる。

#![allow(clippy::cast_precision_loss)]
#![allow(clippy::many_single_char_names)]
#![allow(clippy::needless_range_loop)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::betting::{BetConfig, bet_targets, set_contrib};
use crate::card::Card;
use crate::eval::evaluate;
use crate::hand::StartingHand;
use crate::vcfr::{Accum, Discount, fold_payoff, weighted_sum};

/// ストリート文脈（クローズ時の遷移先を決める）。`usize` はカードインデックス。
#[derive(Debug, Clone, Copy)]
enum Street {
    Flop,
    Turn(usize),
    River(usize, usize),
}

#[derive(Debug)]
enum Node {
    /// ショーダウン終端。`table` は {turn,river} 完成ボードの強さ表インデックス。
    Showdown {
        c0: f64,
        c1: f64,
        table: usize,
    },
    Fold {
        folder: usize,
        c0: f64,
        c1: f64,
    },
    /// 配布チャンス。`children[k]`=カード `cards[k]` の部分木の根、`ranges[k]`=その範囲、
    /// `norm`=正規化定数（ターン45 / リバー44）。
    Chance {
        children: Vec<usize>,
        cards: Vec<usize>,
        ranges: Vec<(usize, usize)>,
        norm: f64,
    },
    Decision {
        player: usize,
        children: Vec<usize>,
    },
}

/// {turn,river} 完成ボードごとの強さ表。
#[derive(Debug)]
struct StrengthTable {
    strength: Vec<u32>,
    sorted: Vec<usize>,
}

/// flop サブゲームの設定。
#[derive(Debug)]
pub struct FlopSpot {
    board: [Card; 3],
    pot: f64,
    stack: f64,
    n: usize,
    ci: Vec<[usize; 2]>,
    masks: Vec<u64>,
    // 学習ホットパスは f32（合計は f64）。range は f32 で保持。
    range0: Vec<f32>,
    range1: Vec<f32>,
    active0: Vec<usize>,
    active1: Vec<usize>,
    /// flop 上にない生きたカード（49枚）。
    live: Vec<usize>,
    /// 完成ボード {turn,river} ごとの強さ表。
    tables: Vec<StrengthTable>,
    /// (turn,river) カード → 強さ表インデックス（52*52 平坦、未使用は `usize::MAX`）。
    table_of: Vec<usize>,
    /// フロップのベット構成（複数サイズ可）。
    bet_flop: BetConfig,
    /// ターン/リバーのベット構成（木を抑えるため通常1サイズ）。
    bet_later: BetConfig,
    threads: usize,
}

/// flop の解。
#[derive(Debug)]
pub struct FlopSolution {
    /// プレイヤー0の期待利得（チップ、配札確率で正規化）。
    pub game_value: f64,
    /// 平均戦略プロファイルの exploitability。
    pub exploitability: f64,
}

/// flop の解＋ルート（OOP 先手）戦略。UI 表示用。
#[derive(Debug)]
pub struct FlopStrategy {
    /// ルート決定ノードのアクションラベル（例: "Check", "Bet 2.5", "All-in"）。
    pub actions: Vec<String>,
    /// レンジのコンボ列（`enumerate_combos` と同順）。
    pub combos: Vec<(Card, Card)>,
    /// `[combo][action]` のルート平均戦略（プレイヤー0＝OOP）。
    pub strategy: Vec<Vec<f64>>,
    pub game_value: f64,
    pub exploitability: f64,
}

/// バケット解の全ツリー＋平均戦略を保持し、ライン（アクション/カード列）でノード戦略を
/// 取り出せるようにしたもの。フロップを1回解けば全ストリート（ターン/リバー）が辿れる。
#[derive(Debug)]
pub struct SolvedFlop {
    nodes: Vec<Node>,
    avg: Vec<Vec<f32>>,
    bucket_of: Vec<usize>,
    root: usize,
}

/// ナビゲーションの1ステップ。
#[derive(Debug, Clone, Copy)]
pub enum NavStep {
    /// 決定ノードで `i` 番目のアクション（子）を選ぶ。
    Action(usize),
    /// チャンスノードでカード（0..52 のインデックス）を配る。
    Card(u8),
}

/// ナビゲーション先ノードのビュー（UI 用）。
#[derive(Debug)]
pub struct NodeView {
    /// 0=flop, 1=turn, 2=river。
    pub street: u8,
    /// 現在のボード（flop 3枚＋配られた turn/river）。
    pub board: Vec<Card>,
    /// 現在の pot（開始 pot＋両者の累積拠出）。
    pub pot: f64,
    /// 手番プレイヤーの残スタック（decision のみ意味を持つ）。
    pub stack: f64,
    /// "decision" | "chance" | "showdown" | "fold"。
    pub kind: String,
    /// 決定ノードの手番（decision のみ）。
    pub to_act: Option<usize>,
    /// 決定ノードのアクションラベル（Check/Bet/Fold/Call/Raise/All-in）。
    pub actions: Vec<String>,
    /// チャンスノードで配れるカード（decision/terminal では空）。
    pub deal_cards: Vec<Card>,
    /// レンジのコンボ列。
    pub combos: Vec<(Card, Card)>,
    /// `[combo][action]` の戦略（decision のみ・バケット→コンボ逆マップ）。
    pub strategy: Vec<Vec<f64>>,
    /// 手番プレイヤーがこのノードに到達する各コンボの重み（グリッド高さ用）。
    pub reach: Vec<f64>,
}

impl FlopSpot {
    /// flop ボード（3枚）上にない全2枚コンボをカノニカル順で返す。
    #[allow(clippy::missing_panics_doc)]
    #[must_use]
    pub fn enumerate_combos(board: [Card; 3]) -> Vec<(Card, Card)> {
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

    /// flop スポットを構築する。`range0`/`range1` は [`enumerate_combos`](Self::enumerate_combos)
    /// と同じ並び・長さ。
    ///
    /// # Panics
    /// レンジ長がコンボ数と一致しない場合パニックする。
    #[allow(clippy::missing_panics_doc)]
    #[must_use]
    pub fn new(
        board: [Card; 3],
        pot: f64,
        stack: f64,
        range0: Vec<f32>,
        range1: Vec<f32>,
        bet_flop: BetConfig,
        bet_later: BetConfig,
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
        let live: Vec<usize> = (0..52usize).filter(|&i| bmask & (1u64 << i) == 0).collect();

        let threads = thread::available_parallelism().map_or(1, std::num::NonZero::get);

        // 完成ボード {turn,river}（live の非順序ペア）ごとの強さ表を**並列**構築。
        // ペアは独立なので embarrassingly parallel（テーブル内容は逐次版と同一＝ロスレス）。
        let pair_list: Vec<(usize, usize)> = {
            let mut v = Vec::with_capacity(live.len() * (live.len() - 1) / 2);
            for (li, &t) in live.iter().enumerate() {
                for &r in &live[li + 1..] {
                    v.push((t, r));
                }
            }
            v
        };
        let build_one = |&(t, r): &(usize, usize)| -> StrengthTable {
            let tcard = Card::from_index(u8::try_from(t).unwrap()).unwrap();
            let rcard = Card::from_index(u8::try_from(r).unwrap()).unwrap();
            let tr_bits = (1u64 << t) | (1u64 << r);
            let strength: Vec<u32> = pairs
                .iter()
                .enumerate()
                .map(|(idx, &(a, b))| {
                    if masks[idx] & tr_bits != 0 {
                        0
                    } else {
                        evaluate(&[a, b, board[0], board[1], board[2], tcard, rcard]).raw()
                    }
                })
                .collect();
            let mut srt: Vec<usize> = (0..n).collect();
            srt.sort_by_key(|&i| strength[i]);
            StrengthTable {
                strength,
                sorted: srt,
            }
        };
        let chunk = pair_list.len().div_ceil(threads.max(1));
        let mut tables: Vec<StrengthTable> = Vec::with_capacity(pair_list.len());
        thread::scope(|scope| {
            let handles: Vec<_> = pair_list
                .chunks(chunk)
                .map(|ch| scope.spawn(|| ch.iter().map(&build_one).collect::<Vec<_>>()))
                .collect();
            for h in handles {
                tables.extend(h.join().expect("table build thread"));
            }
        });
        // テーブル id は pair_list の順（チャンク連結順）と一致する。
        let mut table_of = vec![usize::MAX; 52 * 52];
        for (id, &(t, r)) in pair_list.iter().enumerate() {
            table_of[t * 52 + r] = id;
            table_of[r * 52 + t] = id;
        }

        let active0: Vec<usize> = (0..n).filter(|&i| range0[i] > 0.0).collect();
        let active1: Vec<usize> = (0..n).filter(|&i| range1[i] > 0.0).collect();

        Self {
            board,
            pot,
            stack,
            n,
            ci,
            masks,
            range0,
            range1,
            active0,
            active1,
            live,
            tables,
            table_of,
            bet_flop,
            bet_later,
            threads,
        }
    }

    /// 学習して解（ゲーム価値・exploitability）を返す。
    #[must_use]
    pub fn solve(&self, iterations: usize) -> FlopSolution {
        let (nodes, root, avg) = self.train(iterations, None);
        let (game_value, exploitability) = self.value_expl(&nodes, &avg, root);
        FlopSolution {
            game_value,
            exploitability,
        }
    }

    /// 学習し、ルート（OOP 先手）戦略つきで解を返す（UI 用、exploitability も計算）。
    #[must_use]
    pub fn solve_strategy(&self, iterations: usize) -> FlopStrategy {
        let (nodes, root, avg) = self.train(iterations, None);
        let (game_value, exploitability) = self.value_expl(&nodes, &avg, root);
        self.make_strategy(&nodes, root, &avg, game_value, exploitability)
    }

    /// UI 用の高速版：学習＋ルート戦略のみ（重い value_expl はスキップ）。
    /// `progress` を渡すと各反復後に現在の反復数を書き込む（進捗バー用）。
    #[must_use]
    pub fn solve_strategy_fast(
        &self,
        iterations: usize,
        progress: Option<&AtomicUsize>,
    ) -> FlopStrategy {
        let (nodes, root, avg) = self.train(iterations, progress);
        self.make_strategy(&nodes, root, &avg, 0.0, 0.0)
    }

    fn make_strategy(
        &self,
        nodes: &[Node],
        root: usize,
        avg: &[Vec<f32>],
        game_value: f64,
        exploitability: f64,
    ) -> FlopStrategy {
        let Node::Decision { children, .. } = &nodes[root] else {
            unreachable!("flop root must be a decision");
        };
        let nact = children.len();
        let strat = &avg[root];
        // API は f64。f32 戦略を f64 へ。
        let strategy: Vec<Vec<f64>> = (0..self.n)
            .map(|c| (0..nact).map(|a| f64::from(strat[c * nact + a])).collect())
            .collect();

        FlopStrategy {
            actions: self.root_action_labels(),
            combos: self
                .ci
                .iter()
                .map(|c| {
                    (
                        Card::from_index(c[0] as u8).unwrap(),
                        Card::from_index(c[1] as u8).unwrap(),
                    )
                })
                .collect(),
            strategy,
            game_value,
            exploitability,
        }
    }

    /// alternating DCFR で学習し、(nodes, root, 平均戦略) を返す。
    /// `progress` があれば各反復後に反復数を書き込む。
    fn train(
        &self,
        iterations: usize,
        progress: Option<&AtomicUsize>,
    ) -> (Vec<Node>, usize, Vec<Vec<f32>>) {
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
        let mut pool = Pool::new();
        for t in 1..=iterations {
            let d = Discount::dcfr(t);
            let (a, b) = self.cfr(&nodes, &mut storage, 0, root, &r0, &r1, 0, d, true, &mut pool);
            pool.give(a);
            pool.give(b);
            let (a, b) = self.cfr(&nodes, &mut storage, 0, root, &r0, &r1, 1, d, true, &mut pool);
            pool.give(a);
            pool.give(b);
            if let Some(p) = progress {
                p.store(t, Ordering::Relaxed);
            }
        }

        let avg: Vec<Vec<f32>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => average_strategy_f32(acc, self.n),
                _ => Vec::new(),
            })
            .collect();
        (nodes, root, avg)
    }

    /// MCCFR（チャンスサンプリング）で学習し、(nodes, root, 平均戦略) を返す。
    /// 1反復はランナウト1本のみ＝全列挙より桁で軽いが、収束に多くの反復が要る。
    fn train_mc(
        &self,
        iterations: usize,
        progress: Option<&AtomicUsize>,
    ) -> (Vec<Node>, usize, Vec<Vec<f32>>) {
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
        let mut pool = Pool::new();
        let mut rng = McRng::new(0x1234_5678_9abc_def0);
        let nlive = self.live.len();
        for t in 1..=iterations {
            // common random numbers: ターン/リバーを1回だけサンプルし全分岐で共有。
            let turn_card = self.live[rng.below(nlive)];
            let river_card = loop {
                let rc = self.live[rng.below(nlive)];
                if rc != turn_card {
                    break rc;
                }
            };
            let w = t as f64;
            let (a, b) =
                self.cfr_mc(&nodes, &mut storage, root, &r0, &r1, 0, w, turn_card, river_card, 0, &mut pool);
            pool.give(a);
            pool.give(b);
            let (a, b) =
                self.cfr_mc(&nodes, &mut storage, root, &r0, &r1, 1, w, turn_card, river_card, 0, &mut pool);
            pool.give(a);
            pool.give(b);
            if let Some(p) = progress {
                p.store(t, Ordering::Relaxed);
            }
        }

        let avg: Vec<Vec<f32>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => average_strategy_f32(acc, self.n),
                _ => Vec::new(),
            })
            .collect();
        (nodes, root, avg)
    }

    /// MCCFR で学習しルート戦略を返す（UI/事前計算用、value_expl はスキップ）。
    #[must_use]
    pub fn solve_strategy_mc(&self, iterations: usize, progress: Option<&AtomicUsize>) -> FlopStrategy {
        let (nodes, root, avg) = self.train_mc(iterations, progress);
        self.make_strategy(&nodes, root, &avg, 0.0, 0.0)
    }

    /// 平均戦略のゲーム価値と exploitability を計算する（冷経路＝f64 で計算。f32 から変換）。
    fn value_expl(&self, nodes: &[Node], avg: &[Vec<f32>], root: usize) -> (f64, f64) {
        let r0: Vec<f64> = self.range0.iter().map(|&x| f64::from(x)).collect();
        let r1: Vec<f64> = self.range1.iter().map(|&x| f64::from(x)).collect();
        let avg64: Vec<Vec<f64>> = avg
            .iter()
            .map(|row| row.iter().map(|&x| f64::from(x)).collect())
            .collect();
        let total_mass = self.total_deal_mass();
        let (cfv0, cfv1) = self.eval_avg(nodes, &avg64, root, &r0, &r1);
        let ev0 = weighted_sum(&r0, &cfv0, &self.active0) / total_mass;
        let ev1 = weighted_sum(&r1, &cfv1, &self.active1) / total_mass;
        let br0 = self.br_cfv(nodes, &avg64, 0, root, &r1);
        let br1 = self.br_cfv(nodes, &avg64, 1, root, &r0);
        let bv0 = weighted_sum(&r0, &br0, &self.active0) / total_mass;
        let bv1 = weighted_sum(&r1, &br1, &self.active1) / total_mass;
        (ev0, f64::midpoint(bv0 - ev0, bv1 - ev1))
    }

    /// ルート決定ノード（OOP 先手, to_call=0）のアクションラベル。
    fn root_action_labels(&self) -> Vec<String> {
        let mut labels = vec!["Check".to_string()];
        for t in bet_targets(&self.bet_flop, self.pot, self.stack, 0, [0.0, 0.0], 0.0) {
            if t >= self.stack - 1e-9 {
                labels.push("All-in".to_string());
            } else {
                labels.push(format!("Bet {t:.1}"));
            }
        }
        labels
    }

    /// クラス頻度（[`StartingHand::all`] 順, 長さ 169）を board 上のコンボ範囲
    /// （[`enumerate_combos`](Self::enumerate_combos) 順）へ変換する。
    #[must_use]
    pub fn combo_range_from_classes(board: [Card; 3], class_freq: &[f64]) -> Vec<f32> {
        let lut: HashMap<StartingHand, f64> = StartingHand::all()
            .into_iter()
            .zip(class_freq.iter().copied())
            .collect();
        Self::enumerate_combos(board)
            .iter()
            .map(|&(a, b)| lut.get(&StartingHand::from_cards(a, b)).copied().unwrap_or(0.0) as f32)
            .collect()
    }

    fn total_deal_mass(&self) -> f64 {
        let mut total = 0.0;
        for &i in &self.active0 {
            for &j in &self.active1 {
                if self.masks[i] & self.masks[j] == 0 {
                    total += f64::from(self.range0[i]) * f64::from(self.range1[j]);
                }
            }
        }
        total
    }

    // ---- ツリー構築 ----

    fn build_tree(&self) -> (Vec<Node>, usize) {
        let mut nodes = Vec::new();
        let root = self.build(&mut nodes, 0, 0.0, 0.0, 0.0, Street::Flop);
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

        let cfg = if matches!(street, Street::Flop) {
            &self.bet_flop
        } else {
            &self.bet_later
        };
        for t in bet_targets(cfg, self.pot, self.stack, player, inv, to_call) {
            let (nc0, nc1) = set_contrib(c0, c1, player, t);
            let opp_to_call = t - inv[1 - player];
            children.push(self.build(nodes, 1 - player, nc0, nc1, opp_to_call, street));
        }

        push(nodes, Node::Decision { player, children })
    }

    /// ベッティングが閉じたときの遷移。
    fn close(&self, nodes: &mut Vec<Node>, c0: f64, c1: f64, street: Street) -> usize {
        match street {
            Street::Flop => self.build_chance(nodes, c0, c1, None),
            Street::Turn(t) => self.build_chance(nodes, c0, c1, Some(t)),
            Street::River(t, r) => {
                let table = self.table_of[t * 52 + r];
                push(nodes, Node::Showdown { c0, c1, table })
            }
        }
    }

    /// 配布チャンスを作る。`after_turn=None` ならターン配布（norm 45）、
    /// `Some(t)` なら（ターン t の後の）リバー配布（norm 44）。
    fn build_chance(
        &self,
        nodes: &mut Vec<Node>,
        c0: f64,
        c1: f64,
        after_turn: Option<usize>,
    ) -> usize {
        let (deal_cards, norm): (Vec<usize>, f64) = match after_turn {
            None => (self.live.clone(), 45.0),
            Some(t) => (
                self.live.iter().copied().filter(|&c| c != t).collect(),
                44.0,
            ),
        };
        let mut children = Vec::with_capacity(deal_cards.len());
        let mut ranges = Vec::with_capacity(deal_cards.len());
        for &card in &deal_cards {
            let start = nodes.len();
            let next_street = match after_turn {
                None => Street::Turn(card),
                Some(t) => Street::River(t, card),
            };
            let child = self.build(nodes, 0, c0, c1, 0.0, next_street);
            ranges.push((start, child));
            children.push(child);
        }
        push(
            nodes,
            Node::Chance {
                children,
                cards: deal_cards,
                ranges,
                norm,
            },
        )
    }

    // ---- CFR ----

    #[allow(clippy::too_many_arguments)]
    fn cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
        node: usize,
        reach0: &[f32],
        reach1: &[f32],
        update_player: usize,
        disc: Discount,
        parallel: bool,
        pool: &mut Pool,
    ) -> (Vec<f32>, Vec<f32>) {
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => {
                let mut c0 = pool.take(self.n);
                let mut c1 = pool.take(self.n);
                self.terminal_into(&mut c0, &nodes[node], 0, reach1);
                self.terminal_into(&mut c1, &nodes[node], 1, reach0);
                (c0, c1)
            }
            Node::Chance {
                children,
                cards,
                ranges,
                norm,
            } => self.chance_cfr(
                nodes,
                storage,
                offset,
                children,
                cards,
                ranges,
                *norm,
                reach0,
                reach1,
                update_player,
                disc,
                parallel,
                pool,
            ),
            Node::Decision { player, children } => {
                let player = *player;
                let nact = children.len();
                let mut strat = pool.take(self.n * nact);
                current_strategy_f32(&storage[node - offset], self.n, &mut strat);
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f32>> = Vec::with_capacity(nact);
                let mut opp_cfv = pool.take(self.n);
                let mut ra = pool.take(self.n);
                for a in 0..nact {
                    ra.copy_from_slice(acting);
                    for c in 0..self.n {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.cfr(
                            nodes, storage, offset, children[a], &ra, reach1, update_player, disc,
                            parallel, pool,
                        )
                    } else {
                        self.cfr(
                            nodes, storage, offset, children[a], reach0, &ra, update_player, disc,
                            parallel, pool,
                        )
                    };
                    if player == 0 {
                        for c in 0..self.n {
                            opp_cfv[c] += c1v[c];
                        }
                        pool.give(c1v);
                        per_action.push(c0v);
                    } else {
                        for c in 0..self.n {
                            opp_cfv[c] += c0v[c];
                        }
                        pool.give(c0v);
                        per_action.push(c1v);
                    }
                }
                pool.give(ra);

                let mut node_acting = pool.take(self.n);
                for a in 0..nact {
                    let pa = &per_action[a];
                    for c in 0..self.n {
                        node_acting[c] += strat[c * nact + a] * pa[c];
                    }
                }

                if player == update_player {
                    let accum = &mut storage[node - offset];
                    for c in 0..self.n {
                        let base = c * nact;
                        for a in 0..nact {
                            // DCFR: 累積 regret を符号別に割引（負も保持）。計算は f64・保存は f32。
                            let prev = f64::from(accum.regret[base + a]);
                            let d = if prev > 0.0 { disc.pos } else { disc.neg };
                            accum.regret[base + a] = (prev * d
                                + f64::from(per_action[a][c])
                                - f64::from(node_acting[c]))
                                as f32;
                            accum.strategy_sum[base + a] = (f64::from(accum.strategy_sum[base + a])
                                * disc.strat
                                + f64::from(acting[c]) * f64::from(strat[base + a]))
                                as f32;
                        }
                    }
                }

                pool.give(strat);
                for v in per_action {
                    pool.give(v);
                }

                if player == 0 {
                    (node_acting, opp_cfv)
                } else {
                    (opp_cfv, node_acting)
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn chance_cfr(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
        children: &[usize],
        cards: &[usize],
        ranges: &[(usize, usize)],
        norm: f64,
        reach0: &[f32],
        reach1: &[f32],
        update_player: usize,
        disc: Discount,
        parallel: bool,
        pool: &mut Pool,
    ) -> (Vec<f32>, Vec<f32>) {
        let nchild = children.len();
        let inv = (1.0 / norm) as f32;
        let mut cfv0 = pool.take(self.n);
        let mut cfv1 = pool.take(self.n);

        if parallel && nchild > 1 {
            // トップチャンスのみ。子ごとの reach を用意（クローンは nchild 回で軽微）。
            let mut child_r0 = Vec::with_capacity(nchild);
            let mut child_r1 = Vec::with_capacity(nchild);
            for &card in cards {
                let bit = 1u64 << card;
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
                        // 各スレッドは自前のプールを持つ（共有不可）。
                        let mut local = Pool::new();
                        for job in group.iter_mut() {
                            job.result = self.cfr(
                                nodes, job.slice, job.offset, job.child, job.r0, job.r1,
                                update_player, disc, false, &mut local,
                            );
                        }
                    });
                }
            });
            for (k, job) in jobs.iter().enumerate() {
                let (c0v, c1v) = &job.result;
                let bit = 1u64 << cards[k];
                for c in 0..self.n {
                    if self.masks[c] & bit == 0 {
                        cfv0[c] += c0v[c];
                        cfv1[c] += c1v[c];
                    }
                }
            }
            for job in jobs {
                pool.give(job.result.0);
                pool.give(job.result.1);
            }
        } else {
            for k in 0..nchild {
                let bit = 1u64 << cards[k];
                let mut r0 = pool.take(self.n);
                let mut r1 = pool.take(self.n);
                r0.copy_from_slice(reach0);
                r1.copy_from_slice(reach1);
                for c in 0..self.n {
                    if self.masks[c] & bit != 0 {
                        r0[c] = 0.0;
                        r1[c] = 0.0;
                    }
                }
                let (c0v, c1v) = self.cfr(
                    nodes, storage, offset, children[k], &r0, &r1, update_player, disc, false, pool,
                );
                pool.give(r0);
                pool.give(r1);
                for c in 0..self.n {
                    if self.masks[c] & bit == 0 {
                        cfv0[c] += c0v[c];
                        cfv1[c] += c1v[c];
                    }
                }
                pool.give(c0v);
                pool.give(c1v);
            }
        }

        for c in 0..self.n {
            cfv0[c] *= inv;
            cfv1[c] *= inv;
        }
        (cfv0, cfv1)
    }

    /// MCCFR（チャンスサンプリング＋common random numbers）の CFR 再帰。
    /// 反復ごとに事前サンプルした `turn_card`/`river_card` を**全分岐で共有**して分散を抑える。
    /// チャンスは該当カードへ進み `nchild/norm` 倍にスケール（不偏）。決定は全アクション。
    /// regret は CFR+（0下限）、累積戦略は線形平均（`iter_weight`）＝高分散サンプリングに頑健。
    /// `street`: 0=次がターン, 1=次がリバー。単一スレッド（offset=0）。
    #[allow(clippy::too_many_arguments)]
    fn cfr_mc(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        node: usize,
        reach0: &[f32],
        reach1: &[f32],
        update_player: usize,
        iter_weight: f64,
        turn_card: usize,
        river_card: usize,
        street: usize,
        pool: &mut Pool,
    ) -> (Vec<f32>, Vec<f32>) {
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => {
                let mut c0 = pool.take(self.n);
                let mut c1 = pool.take(self.n);
                self.terminal_into(&mut c0, &nodes[node], 0, reach1);
                self.terminal_into(&mut c1, &nodes[node], 1, reach0);
                (c0, c1)
            }
            Node::Chance {
                children, cards, norm, ..
            } => {
                let nchild = children.len();
                // common random numbers: このストリートの共有サンプルカードへ進む。
                let target = if street == 0 { turn_card } else { river_card };
                let k = cards
                    .iter()
                    .position(|&c| c == target)
                    .expect("shared sampled card must be in chance node");
                let bit = 1u64 << cards[k];
                let mut r0 = pool.take(self.n);
                let mut r1 = pool.take(self.n);
                r0.copy_from_slice(reach0);
                r1.copy_from_slice(reach1);
                for c in 0..self.n {
                    if self.masks[c] & bit != 0 {
                        r0[c] = 0.0;
                        r1[c] = 0.0;
                    }
                }
                let (c0v, c1v) = self.cfr_mc(
                    nodes,
                    storage,
                    children[k],
                    &r0,
                    &r1,
                    update_player,
                    iter_weight,
                    turn_card,
                    river_card,
                    street + 1,
                    pool,
                );
                pool.give(r0);
                pool.give(r1);
                let scale = (nchild as f64 / norm) as f32;
                let mut cfv0 = pool.take(self.n);
                let mut cfv1 = pool.take(self.n);
                for c in 0..self.n {
                    if self.masks[c] & bit == 0 {
                        cfv0[c] = c0v[c] * scale;
                        cfv1[c] = c1v[c] * scale;
                    }
                }
                pool.give(c0v);
                pool.give(c1v);
                (cfv0, cfv1)
            }
            Node::Decision { player, children } => {
                let player = *player;
                let nact = children.len();
                let mut strat = pool.take(self.n * nact);
                current_strategy_f32(&storage[node], self.n, &mut strat);
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f32>> = Vec::with_capacity(nact);
                let mut opp_cfv = pool.take(self.n);
                let mut ra = pool.take(self.n);
                for a in 0..nact {
                    ra.copy_from_slice(acting);
                    for c in 0..self.n {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.cfr_mc(nodes, storage, children[a], &ra, reach1, update_player, iter_weight, turn_card, river_card, street, pool)
                    } else {
                        self.cfr_mc(nodes, storage, children[a], reach0, &ra, update_player, iter_weight, turn_card, river_card, street, pool)
                    };
                    if player == 0 {
                        for c in 0..self.n {
                            opp_cfv[c] += c1v[c];
                        }
                        pool.give(c1v);
                        per_action.push(c0v);
                    } else {
                        for c in 0..self.n {
                            opp_cfv[c] += c0v[c];
                        }
                        pool.give(c0v);
                        per_action.push(c1v);
                    }
                }
                pool.give(ra);

                let mut node_acting = pool.take(self.n);
                for a in 0..nact {
                    let pa = &per_action[a];
                    for c in 0..self.n {
                        node_acting[c] += strat[c * nact + a] * pa[c];
                    }
                }

                if player == update_player {
                    let accum = &mut storage[node];
                    for c in 0..self.n {
                        let base = c * nact;
                        for a in 0..nact {
                            // CFR+: 累積 regret を 0 下限。累積戦略は線形平均（iter_weight=t）。
                            accum.regret[base + a] = (f64::from(accum.regret[base + a])
                                + f64::from(per_action[a][c])
                                - f64::from(node_acting[c]))
                                .max(0.0) as f32;
                            accum.strategy_sum[base + a] = (f64::from(accum.strategy_sum[base + a])
                                + iter_weight * f64::from(acting[c]) * f64::from(strat[base + a]))
                                as f32;
                        }
                    }
                }

                pool.give(strat);
                for v in per_action {
                    pool.give(v);
                }

                if player == 0 {
                    (node_acting, opp_cfv)
                } else {
                    (opp_cfv, node_acting)
                }
            }
        }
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
                children,
                cards,
                norm,
                ..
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
                let inv = 1.0 / norm;
                for c in 0..self.n {
                    cfv0[c] *= inv;
                    cfv1[c] *= inv;
                }
                (cfv0, cfv1)
            }
            Node::Decision { player, children } => {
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
                children,
                cards,
                norm,
                ..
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
                let inv = 1.0 / norm;
                for c in 0..self.n {
                    cfv[c] *= inv;
                }
                cfv
            }
            Node::Decision { player, children } => {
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
            Node::Showdown { c0, c1, table } => {
                let (w, l, tie) = if player == 0 {
                    (self.pot + c1, *c0, (self.pot + c1 - c0) * 0.5)
                } else {
                    (self.pot + c0, *c1, (self.pot + c0 - c1) * 0.5)
                };
                let tbl = &self.tables[*table];
                crate::showdown::showdown_cfv(
                    &self.ci,
                    &tbl.sorted,
                    &tbl.strength,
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

    // ---- バケッティング（mean-field 近似・高速版） ----

    /// 強度バケットを構築する（全ランナウト平均強度で k 分位・コンボ単位カード除去は捨てる）。
    fn make_buckets(&self, nbuckets: usize) -> Buckets {
        let n = self.n;
        let k = nbuckets.clamp(1, n);

        // コンボ・スコア = 生存ランナウトでの平均強度（≒エクイティ）。
        let mut score = vec![0.0f64; n];
        let mut cnt = vec![0u32; n];
        for tbl in &self.tables {
            for m in 0..n {
                let s = tbl.strength[m];
                if s > 0 {
                    score[m] += f64::from(s);
                    cnt[m] += 1;
                }
            }
        }
        for m in 0..n {
            if cnt[m] > 0 {
                score[m] /= f64::from(cnt[m]);
            }
        }

        // スコア昇順に並べ、等個数で k バケットへ割当て。
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| score[a].partial_cmp(&score[b]).unwrap());
        let mut bucket_of = vec![0usize; n];
        for (rank, &m) in order.iter().enumerate() {
            bucket_of[m] = (rank * k / n).min(k - 1);
        }

        // 配られたカード除去の近似: バケット到達を「そのカードを含まないコンボの range 比」で按分。
        let mut tot0 = vec![0.0f64; k];
        let mut tot1 = vec![0.0f64; k];
        let mut blk0 = vec![0.0f64; k * 52];
        let mut blk1 = vec![0.0f64; k * 52];
        for m in 0..n {
            let b = bucket_of[m];
            let r0 = f64::from(self.range0[m]);
            let r1 = f64::from(self.range1[m]);
            tot0[b] += r0;
            tot1[b] += r1;
            for &card in &self.ci[m] {
                blk0[b * 52 + card] += r0;
                blk1[b * 52 + card] += r1;
            }
        }
        let mut survive0 = vec![1.0f32; k * 52];
        let mut survive1 = vec![1.0f32; k * 52];
        for b in 0..k {
            for c in 0..52 {
                if tot0[b] > 0.0 {
                    survive0[b * 52 + c] = (1.0 - blk0[b * 52 + c] / tot0[b]) as f32;
                }
                if tot1[b] > 0.0 {
                    survive1[b * 52 + c] = (1.0 - blk1[b * 52 + c] / tot1[b]) as f32;
                }
            }
        }

        // ランナウト（table）ごとのバケット代表強度＋強度昇順。
        let mut bstrength = Vec::with_capacity(self.tables.len());
        let mut bsorted = Vec::with_capacity(self.tables.len());
        for tbl in &self.tables {
            let mut sum = vec![0.0f64; k];
            let mut cn = vec![0u32; k];
            for m in 0..n {
                let s = tbl.strength[m];
                if s > 0 {
                    let b = bucket_of[m];
                    sum[b] += f64::from(s);
                    cn[b] += 1;
                }
            }
            let bs: Vec<u32> = (0..k)
                .map(|b| if cn[b] > 0 { (sum[b] / f64::from(cn[b])) as u32 } else { 0 })
                .collect();
            let mut so: Vec<usize> = (0..k).collect();
            so.sort_by_key(|&b| bs[b]);
            bstrength.push(bs);
            bsorted.push(so);
        }

        Buckets {
            k,
            bucket_of,
            survive0,
            survive1,
            bstrength,
            bsorted,
        }
    }

    /// バケッティング近似で学習しルート戦略を返す（事前計算用・高速）。
    /// コンボ間カード除去（ブロッカー）を捨てる代わりに 1176→`nbuckets` で大幅高速化。
    #[must_use]
    pub fn solve_strategy_bucketed(
        &self,
        iterations: usize,
        nbuckets: usize,
        progress: Option<&AtomicUsize>,
    ) -> FlopStrategy {
        let bk = self.make_buckets(nbuckets);
        let (nodes, root, avg) = self.train_b(&bk, iterations, progress);
        let Node::Decision { children, .. } = &nodes[root] else {
            unreachable!("flop root must be a decision");
        };
        let nact = children.len();
        let strat = &avg[root];
        // バケット戦略をコンボへ逆マップ。
        let strategy: Vec<Vec<f64>> = (0..self.n)
            .map(|c| {
                let b = bk.bucket_of[c];
                (0..nact).map(|a| f64::from(strat[b * nact + a])).collect()
            })
            .collect();
        FlopStrategy {
            actions: self.root_action_labels(),
            combos: self
                .ci
                .iter()
                .map(|c| {
                    (
                        Card::from_index(c[0] as u8).unwrap(),
                        Card::from_index(c[1] as u8).unwrap(),
                    )
                })
                .collect(),
            strategy,
            game_value: 0.0,
            exploitability: 0.0,
        }
    }

    /// バケット解の全ツリー＋平均戦略を保持した [`SolvedFlop`] を返す（ストリート横断ナビ用）。
    #[must_use]
    pub fn solve_tree_bucketed(
        &self,
        iterations: usize,
        nbuckets: usize,
        progress: Option<&AtomicUsize>,
    ) -> SolvedFlop {
        let bk = self.make_buckets(nbuckets);
        let (nodes, root, avg) = self.train_b(&bk, iterations, progress);
        SolvedFlop {
            nodes,
            avg,
            bucket_of: bk.bucket_of,
            root,
        }
    }

    /// 決定ノードのアクションラベル（`build` の子順と一致：Check/Bet… or Fold/Call/Raise…）。
    fn decision_labels(&self, player: usize, inv: [f64; 2], to_call: f64, street: Street) -> Vec<String> {
        let mut labels = if to_call == 0.0 {
            vec!["Check".to_string()]
        } else {
            vec!["Fold".to_string(), "Call".to_string()]
        };
        let cfg = if matches!(street, Street::Flop) {
            &self.bet_flop
        } else {
            &self.bet_later
        };
        for t in bet_targets(cfg, self.pot, self.stack, player, inv, to_call) {
            if t >= self.stack - 1e-9 {
                labels.push("All-in".to_string());
            } else if to_call == 0.0 {
                labels.push(format!("Bet {t:.1}"));
            } else {
                labels.push(format!("Raise {t:.1}"));
            }
        }
        labels
    }

    /// ライン（アクション/カード列）を辿って到達ノードのビューを返す。`build` と同じ遷移規則で
    /// ベッティング文脈（拠出・to_call・street）と各プレイヤーの到達重みを再構築する。
    #[must_use]
    #[allow(clippy::missing_panics_doc)]
    pub fn navigate(&self, sf: &SolvedFlop, line: &[NavStep]) -> Option<NodeView> {
        let mut node = sf.root;
        let mut player = 0usize;
        let mut c = [0.0f64, 0.0];
        let mut to_call = 0.0f64;
        let mut street = Street::Flop;
        // 表示用の到達重み（コンボ単位）。
        let mut reach = [
            self.range0.iter().map(|&x| f64::from(x)).collect::<Vec<_>>(),
            self.range1.iter().map(|&x| f64::from(x)).collect::<Vec<_>>(),
        ];

        for step in line {
            match (&sf.nodes[node], step) {
                (Node::Decision { children, .. }, &NavStep::Action(i)) => {
                    if i >= children.len() {
                        return None;
                    }
                    let nact = children.len();
                    // 到達重み更新（手番プレイヤーのみ・選んだアクション確率を掛ける）。
                    let strat = &sf.avg[node];
                    for combo in 0..self.n {
                        let b = sf.bucket_of[combo];
                        reach[player][combo] *= f64::from(strat[b * nact + i]);
                    }
                    let inv = c;
                    if to_call == 0.0 {
                        if i == 0 {
                            // Check。player0 なら相手へ、player1 なら close（street 据え置き）。
                            if player == 0 {
                                player = 1;
                            }
                        } else {
                            let cfg = if matches!(street, Street::Flop) {
                                &self.bet_flop
                            } else {
                                &self.bet_later
                            };
                            let t = bet_targets(cfg, self.pot, self.stack, player, inv, to_call)[i - 1];
                            c[player] = t;
                            to_call = t - inv[1 - player];
                            player = 1 - player;
                        }
                    } else if i == 0 {
                        // Fold（終端へ）。
                    } else if i == 1 {
                        // Call（close へ・拠出を揃える）。
                        c[player] = inv[1 - player];
                        to_call = 0.0;
                    } else {
                        let cfg = if matches!(street, Street::Flop) {
                            &self.bet_flop
                        } else {
                            &self.bet_later
                        };
                        let t = bet_targets(cfg, self.pot, self.stack, player, inv, to_call)[i - 2];
                        c[player] = t;
                        to_call = t - inv[1 - player];
                        player = 1 - player;
                    }
                    node = children[i];
                }
                (Node::Chance { children, cards, .. }, &NavStep::Card(card)) => {
                    let pos = cards.iter().position(|&cc| cc == card as usize)?;
                    let bit = 1u64 << card;
                    for combo in 0..self.n {
                        if self.masks[combo] & bit != 0 {
                            reach[0][combo] = 0.0;
                            reach[1][combo] = 0.0;
                        }
                    }
                    node = children[pos];
                    street = match street {
                        Street::Flop => Street::Turn(card as usize),
                        Street::Turn(t) => Street::River(t, card as usize),
                        Street::River(..) => return None,
                    };
                    player = 0;
                    to_call = 0.0;
                }
                _ => return None,
            }
        }

        Some(self.node_view(sf, node, player, c, to_call, street, &reach))
    }

    #[allow(clippy::too_many_arguments)]
    fn node_view(
        &self,
        sf: &SolvedFlop,
        node: usize,
        player: usize,
        c: [f64; 2],
        to_call: f64,
        street: Street,
        reach: &[Vec<f64>; 2],
    ) -> NodeView {
        let (street_id, board) = match street {
            Street::Flop => (0u8, vec![self.board[0], self.board[1], self.board[2]]),
            Street::Turn(t) => (
                1,
                vec![
                    self.board[0],
                    self.board[1],
                    self.board[2],
                    Card::from_index(t as u8).unwrap(),
                ],
            ),
            Street::River(t, r) => (
                2,
                vec![
                    self.board[0],
                    self.board[1],
                    self.board[2],
                    Card::from_index(t as u8).unwrap(),
                    Card::from_index(r as u8).unwrap(),
                ],
            ),
        };
        let combos: Vec<(Card, Card)> = self
            .ci
            .iter()
            .map(|cc| {
                (
                    Card::from_index(cc[0] as u8).unwrap(),
                    Card::from_index(cc[1] as u8).unwrap(),
                )
            })
            .collect();
        let pot = self.pot + c[0] + c[1];

        match &sf.nodes[node] {
            Node::Decision { children, .. } => {
                let nact = children.len();
                let strat = &sf.avg[node];
                let strategy: Vec<Vec<f64>> = (0..self.n)
                    .map(|combo| {
                        let b = sf.bucket_of[combo];
                        (0..nact).map(|a| f64::from(strat[b * nact + a])).collect()
                    })
                    .collect();
                NodeView {
                    street: street_id,
                    board,
                    pot,
                    stack: self.stack - c[player],
                    kind: "decision".to_string(),
                    to_act: Some(player),
                    actions: self.decision_labels(player, c, to_call, street),
                    deal_cards: Vec::new(),
                    combos,
                    strategy,
                    reach: reach[player].clone(),
                }
            }
            Node::Chance { cards, .. } => NodeView {
                street: street_id,
                board,
                pot,
                stack: 0.0,
                kind: "chance".to_string(),
                to_act: None,
                actions: Vec::new(),
                deal_cards: cards
                    .iter()
                    .map(|&cc| Card::from_index(cc as u8).unwrap())
                    .collect(),
                combos,
                strategy: Vec::new(),
                reach: reach[0].clone(),
            },
            Node::Showdown { .. } | Node::Fold { .. } => {
                let kind = if matches!(&sf.nodes[node], Node::Fold { .. }) {
                    "fold"
                } else {
                    "showdown"
                };
                NodeView {
                    street: street_id,
                    board,
                    pot,
                    stack: 0.0,
                    kind: kind.to_string(),
                    to_act: None,
                    actions: Vec::new(),
                    deal_cards: Vec::new(),
                    combos,
                    strategy: Vec::new(),
                    reach: reach[0].clone(),
                }
            }
        }
    }

    /// バケット版の alternating DCFR 学習。
    fn train_b(
        &self,
        bk: &Buckets,
        iterations: usize,
        progress: Option<&AtomicUsize>,
    ) -> (Vec<Node>, usize, Vec<Vec<f32>>) {
        let (nodes, root) = self.build_tree();
        let mut storage: Vec<Accum> = nodes
            .iter()
            .map(|nd| match nd {
                Node::Decision { children, .. } => Accum::new(bk.k, children.len()),
                _ => Accum::new(bk.k, 0),
            })
            .collect();

        // ルート（バケット単位）の到達 = バケットの range 合計。
        let mut r0 = vec![0.0f32; bk.k];
        let mut r1 = vec![0.0f32; bk.k];
        for m in 0..self.n {
            r0[bk.bucket_of[m]] += self.range0[m];
            r1[bk.bucket_of[m]] += self.range1[m];
        }

        let mut pool = Pool::new();
        for t in 1..=iterations {
            let d = Discount::dcfr(t);
            let (a, b) = self.cfr_b(&nodes, &mut storage, 0, root, &r0, &r1, 0, d, true, &mut pool, bk);
            pool.give(a);
            pool.give(b);
            let (a, b) = self.cfr_b(&nodes, &mut storage, 0, root, &r0, &r1, 1, d, true, &mut pool, bk);
            pool.give(a);
            pool.give(b);
            if let Some(p) = progress {
                p.store(t, Ordering::Relaxed);
            }
        }

        let avg: Vec<Vec<f32>> = storage
            .iter()
            .zip(&nodes)
            .map(|(acc, nd)| match nd {
                Node::Decision { .. } => average_strategy_f32(acc, bk.k),
                _ => Vec::new(),
            })
            .collect();
        (nodes, root, avg)
    }

    #[allow(clippy::too_many_arguments)]
    fn cfr_b(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
        node: usize,
        reach0: &[f32],
        reach1: &[f32],
        update_player: usize,
        disc: Discount,
        parallel: bool,
        pool: &mut Pool,
        bk: &Buckets,
    ) -> (Vec<f32>, Vec<f32>) {
        let k = bk.k;
        match &nodes[node] {
            Node::Showdown { .. } | Node::Fold { .. } => {
                let mut c0 = pool.take(k);
                let mut c1 = pool.take(k);
                self.terminal_b(&mut c0, &nodes[node], 0, reach1, bk);
                self.terminal_b(&mut c1, &nodes[node], 1, reach0, bk);
                (c0, c1)
            }
            Node::Chance {
                children,
                cards,
                ranges,
                norm,
            } => self.chance_cfr_b(
                nodes, storage, offset, children, cards, ranges, *norm, reach0, reach1,
                update_player, disc, parallel, pool, bk,
            ),
            Node::Decision { player, children } => {
                let player = *player;
                let nact = children.len();
                let mut strat = pool.take(k * nact);
                current_strategy_f32(&storage[node - offset], k, &mut strat);
                let acting = if player == 0 { reach0 } else { reach1 };

                let mut per_action: Vec<Vec<f32>> = Vec::with_capacity(nact);
                let mut opp_cfv = pool.take(k);
                let mut ra = pool.take(k);
                for a in 0..nact {
                    ra.copy_from_slice(acting);
                    for c in 0..k {
                        ra[c] *= strat[c * nact + a];
                    }
                    let (c0v, c1v) = if player == 0 {
                        self.cfr_b(nodes, storage, offset, children[a], &ra, reach1, update_player, disc, parallel, pool, bk)
                    } else {
                        self.cfr_b(nodes, storage, offset, children[a], reach0, &ra, update_player, disc, parallel, pool, bk)
                    };
                    if player == 0 {
                        for c in 0..k {
                            opp_cfv[c] += c1v[c];
                        }
                        pool.give(c1v);
                        per_action.push(c0v);
                    } else {
                        for c in 0..k {
                            opp_cfv[c] += c0v[c];
                        }
                        pool.give(c0v);
                        per_action.push(c1v);
                    }
                }
                pool.give(ra);

                let mut node_acting = pool.take(k);
                for a in 0..nact {
                    let pa = &per_action[a];
                    for c in 0..k {
                        node_acting[c] += strat[c * nact + a] * pa[c];
                    }
                }

                if player == update_player {
                    let accum = &mut storage[node - offset];
                    for c in 0..k {
                        let base = c * nact;
                        for a in 0..nact {
                            let prev = f64::from(accum.regret[base + a]);
                            let d = if prev > 0.0 { disc.pos } else { disc.neg };
                            accum.regret[base + a] = (prev * d
                                + f64::from(per_action[a][c])
                                - f64::from(node_acting[c]))
                                as f32;
                            accum.strategy_sum[base + a] = (f64::from(accum.strategy_sum[base + a])
                                * disc.strat
                                + f64::from(acting[c]) * f64::from(strat[base + a]))
                                as f32;
                        }
                    }
                }

                pool.give(strat);
                for v in per_action {
                    pool.give(v);
                }

                if player == 0 {
                    (node_acting, opp_cfv)
                } else {
                    (opp_cfv, node_acting)
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn chance_cfr_b(
        &self,
        nodes: &[Node],
        storage: &mut [Accum],
        offset: usize,
        children: &[usize],
        cards: &[usize],
        ranges: &[(usize, usize)],
        norm: f64,
        reach0: &[f32],
        reach1: &[f32],
        update_player: usize,
        disc: Discount,
        parallel: bool,
        pool: &mut Pool,
        bk: &Buckets,
    ) -> (Vec<f32>, Vec<f32>) {
        let k = bk.k;
        let nchild = children.len();
        let inv = (1.0 / norm) as f32;
        let mut cfv0 = pool.take(k);
        let mut cfv1 = pool.take(k);

        if parallel && nchild > 1 {
            let mut child_r0 = Vec::with_capacity(nchild);
            let mut child_r1 = Vec::with_capacity(nchild);
            for &card in cards {
                let mut r0 = reach0.to_vec();
                let mut r1 = reach1.to_vec();
                for i in 0..k {
                    r0[i] *= bk.survive0[i * 52 + card];
                    r1[i] *= bk.survive1[i * 52 + card];
                }
                child_r0.push(r0);
                child_r1.push(r1);
            }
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
            let mut jobs: Vec<Job> = child_slices
                .into_iter()
                .enumerate()
                .map(|(kk, slice)| Job {
                    child: children[kk],
                    offset: ranges[kk].0,
                    slice,
                    r0: &child_r0[kk],
                    r1: &child_r1[kk],
                    result: (Vec::new(), Vec::new()),
                })
                .collect();
            let chunk = nchild.div_ceil(self.threads.max(1));
            thread::scope(|scope| {
                for group in jobs.chunks_mut(chunk) {
                    scope.spawn(|| {
                        let mut local = Pool::new();
                        for job in group.iter_mut() {
                            job.result = self.cfr_b(
                                nodes, job.slice, job.offset, job.child, job.r0, job.r1,
                                update_player, disc, false, &mut local, bk,
                            );
                        }
                    });
                }
            });
            for (kk, job) in jobs.iter().enumerate() {
                let card = cards[kk];
                let (c0v, c1v) = &job.result;
                for i in 0..k {
                    cfv0[i] += bk.survive0[i * 52 + card] * c0v[i];
                    cfv1[i] += bk.survive1[i * 52 + card] * c1v[i];
                }
            }
            for job in jobs {
                pool.give(job.result.0);
                pool.give(job.result.1);
            }
        } else {
            for kk in 0..nchild {
                let card = cards[kk];
                let mut r0 = pool.take(k);
                let mut r1 = pool.take(k);
                r0.copy_from_slice(reach0);
                r1.copy_from_slice(reach1);
                for i in 0..k {
                    r0[i] *= bk.survive0[i * 52 + card];
                    r1[i] *= bk.survive1[i * 52 + card];
                }
                let (c0v, c1v) = self.cfr_b(
                    nodes, storage, offset, children[kk], &r0, &r1, update_player, disc, false, pool, bk,
                );
                pool.give(r0);
                pool.give(r1);
                for i in 0..k {
                    cfv0[i] += bk.survive0[i * 52 + card] * c0v[i];
                    cfv1[i] += bk.survive1[i * 52 + card] * c1v[i];
                }
                pool.give(c0v);
                pool.give(c1v);
            }
        }

        for c in 0..k {
            cfv0[c] *= inv;
            cfv1[c] *= inv;
        }
        (cfv0, cfv1)
    }

    /// バケット版の終端 cfv（mean-field・コンボ間カード除去なし）。
    fn terminal_b(&self, out: &mut [f32], node: &Node, player: usize, opp_reach: &[f32], bk: &Buckets) {
        match node {
            Node::Showdown { c0, c1, table } => {
                let (w, l, tie) = if player == 0 {
                    (self.pot + c1, *c0, (self.pot + c1 - c0) * 0.5)
                } else {
                    (self.pot + c0, *c1, (self.pot + c0 - c1) * 0.5)
                };
                crate::showdown::showdown_cfv_bucket_f32(
                    out,
                    &bk.bsorted[*table],
                    &bk.bstrength[*table],
                    opp_reach,
                    w,
                    l,
                    tie,
                );
            }
            Node::Fold { folder, c0, c1 } => {
                let u = fold_payoff(self.pot, player, *folder, *c0, *c1);
                crate::showdown::fold_cfv_bucket_f32(out, opp_reach, u);
            }
            Node::Decision { .. } | Node::Chance { .. } => {
                unreachable!("terminal_b on non-terminal node")
            }
        }
    }

    /// [`terminal_cfv`](Self::terminal_cfv) の f32 割当てなし版（学習ループ用）。
    fn terminal_into(&self, out: &mut [f32], node: &Node, player: usize, opp_reach: &[f32]) {
        match node {
            Node::Showdown { c0, c1, table } => {
                let (w, l, tie) = if player == 0 {
                    (self.pot + c1, *c0, (self.pot + c1 - c0) * 0.5)
                } else {
                    (self.pot + c0, *c1, (self.pot + c0 - c1) * 0.5)
                };
                let tbl = &self.tables[*table];
                crate::showdown::showdown_cfv_into_f32(
                    out,
                    &self.ci,
                    &tbl.sorted,
                    &tbl.strength,
                    opp_reach,
                    w,
                    l,
                    tie,
                );
            }
            Node::Fold { folder, c0, c1 } => {
                let u = fold_payoff(self.pot, player, *folder, *c0, *c1);
                crate::showdown::fold_cfv_into_f32(out, &self.ci, opp_reach, u);
            }
            Node::Decision { .. } | Node::Chance { .. } => {
                unreachable!("terminal_into on non-terminal node")
            }
        }
    }
}

/// 強度バケット抽象（mean-field 近似）。コンボ→バケットの写像と、配られたカード除去の
/// 近似（生存率）・ランナウトごとのバケット代表強度を保持する。
struct Buckets {
    k: usize,
    /// コンボ→バケット（長さ n）。
    bucket_of: Vec<usize>,
    /// プレイヤー0の生存率 `[bucket*52 + card]`（そのカードを含まないコンボの range 比）。
    survive0: Vec<f32>,
    survive1: Vec<f32>,
    /// ランナウト（table id）ごとのバケット代表強度（長さ k）。
    bstrength: Vec<Vec<u32>>,
    /// 同上・強度昇順のバケットインデックス。
    bsorted: Vec<Vec<usize>>,
}

/// チャンス並列実行の1ジョブ。
struct Job<'a> {
    child: usize,
    offset: usize,
    slice: &'a mut [Accum],
    r0: &'a [f32],
    r1: &'a [f32],
    result: (Vec<f32>, Vec<f32>),
}

/// f64 バッファのプール（ホットループの割当て削減）。容量ベースで再利用。
struct Pool {
    free: Vec<Vec<f32>>,
}

impl Pool {
    fn new() -> Self {
        Self { free: Vec::new() }
    }

    /// 長さ `len` の 0 埋めバッファを返す（空きがあれば再利用）。
    fn take(&mut self, len: usize) -> Vec<f32> {
        let mut v = self.free.pop().unwrap_or_default();
        v.clear();
        v.resize(len, 0.0);
        v
    }

    fn give(&mut self, v: Vec<f32>) {
        self.free.push(v);
    }
}

fn push(nodes: &mut Vec<Node>, node: Node) -> usize {
    nodes.push(node);
    nodes.len() - 1
}

/// f32 ストレージ（Accum）から f32 戦略を正規化（flop 学習パス専用）。
/// `floor` のとき正の regret のみ（regret matching+）。
fn norm_rows_f32(out: &mut [f32], src: &[f32], n: usize, nact: usize, floor: bool) {
    for c in 0..n {
        let base = c * nact;
        let row = &src[base..base + nact];
        let sum: f32 = if floor {
            row.iter().map(|r| r.max(0.0)).sum()
        } else {
            row.iter().sum()
        };
        if sum > 0.0 {
            for a in 0..nact {
                let v = if floor { row[a].max(0.0) } else { row[a] };
                out[base + a] = v / sum;
            }
        } else {
            let u = 1.0 / nact as f32;
            for a in 0..nact {
                out[base + a] = u;
            }
        }
    }
}

/// 現在戦略（regret matching+）を `out`(f32) へ。
fn current_strategy_f32(acc: &Accum, n: usize, out: &mut [f32]) {
    norm_rows_f32(out, &acc.regret, n, acc.nact, true);
}

/// 平均戦略（累積戦略の正規化）を返す（f32）。
fn average_strategy_f32(acc: &Accum, n: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; n * acc.nact];
    norm_rows_f32(&mut out, &acc.strategy_sum, n, acc.nact, false);
    out
}

/// MCCFR 用の決定的 xorshift 乱数（チャンスサンプリング）。
struct McRng(u64);

impl McRng {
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

#[cfg(test)]
mod perf {
    use super::*;
    use crate::card::Card;
    use std::str::FromStr;
    use std::time::Instant;

    fn argmax(row: &[f64]) -> (usize, f64) {
        let mut bi = 0;
        let mut bv = row[0];
        for (a, &v) in row.iter().enumerate() {
            if v > bv {
                bv = v;
                bi = a;
            }
        }
        (bi, bv)
    }

    /// バケット版 vs 厳密版のアクション一致率＋速度を計測（明示実行・1回）。
    /// 判断基準: 厳密で支配的(>0.7)なアクションが、バケットで別の支配的(>0.5)アクションへ
    /// 反転したコンボ数（NG）。混合化はOK。
    #[test]
    #[ignore = "バケット精度・速度の計測。明示実行"]
    fn bucket_accuracy_and_speed() {
        let board = [
            Card::from_str("Jh").unwrap(),
            Card::from_str("Ts").unwrap(),
            Card::from_str("9c").unwrap(),
        ];
        let combos = FlopSpot::enumerate_combos(board);
        let n = combos.len();
        let cfg_flop = BetConfig {
            bet_fractions: vec![0.5, 1.0],
            raise_fractions: vec![1.0],
            commit_spr: 1.0,
            allow_allin: false,
        };
        let cfg_later = BetConfig {
            bet_fractions: vec![0.75],
            raise_fractions: vec![1.0],
            commit_spr: 1.0,
            allow_allin: false,
        };
        let r0 = vec![1.0f32; n];
        let r1 = vec![1.0f32; n];
        let spot = FlopSpot::new(board, 5.0, 97.5, r0, r1, cfg_flop, cfg_later);
        let iters = 64usize;

        let t = Instant::now();
        let ex = spot.solve_strategy_fast(iters, None);
        let t_ex = t.elapsed().as_secs_f64();
        let nact = ex.actions.len();
        eprintln!("[exact] {iters} iters: {t_ex:.1}s, {nact} actions");

        for k in [24usize, 48, 96] {
            let t = Instant::now();
            let bu = spot.solve_strategy_bucketed(iters, k, None);
            let t_bu = t.elapsed().as_secs_f64();
            let mut ng = 0usize;
            let mut l1 = 0.0f64;
            for c in 0..n {
                let (ei, ev) = argmax(&ex.strategy[c]);
                let (bi, bv) = argmax(&bu.strategy[c]);
                for a in 0..nact {
                    l1 += (ex.strategy[c][a] - bu.strategy[c][a]).abs();
                }
                if ev > 0.7 && bi != ei && bv > 0.5 {
                    ng += 1;
                }
            }
            eprintln!(
                "[bucket k={k:>3}] {t_bu:.2}s ({:.1}x faster)  NG={ng}/{n} ({:.2}%)  L1/combo={:.3}",
                t_ex / t_bu,
                100.0 * ng as f64 / n as f64,
                l1 / n as f64
            );
        }
    }

    /// ナビゲーションのスモーク：flop→(check,check)→turn→(check,check)→river を辿れるか。
    #[test]
    #[ignore = "ナビゲーション確認。明示実行"]
    fn nav_smoke() {
        let board = [
            Card::from_str("Jh").unwrap(),
            Card::from_str("Ts").unwrap(),
            Card::from_str("9c").unwrap(),
        ];
        let n = FlopSpot::enumerate_combos(board).len();
        let cfg = BetConfig {
            bet_fractions: vec![0.5, 1.0],
            raise_fractions: vec![1.0],
            commit_spr: 1.0,
            allow_allin: false,
        };
        let spot = FlopSpot::new(board, 5.0, 97.5, vec![1.0; n], vec![1.0; n], cfg.clone(), cfg);
        let sf = spot.solve_tree_bucketed(16, 8, None);

        // フロップルート。
        let root = spot.navigate(&sf, &[]).unwrap();
        eprintln!("[root] street={} kind={} actions={:?}", root.street, root.kind, root.actions);
        assert_eq!(root.street, 0);
        assert_eq!(root.kind, "decision");
        assert_eq!(root.to_act, Some(0));
        assert_eq!(root.strategy.len(), n);

        // OOP check → IP の決定ノード。
        let oop_check = spot.navigate(&sf, &[NavStep::Action(0)]).unwrap();
        eprintln!("[oop check] kind={} to_act={:?} actions={:?}", oop_check.kind, oop_check.to_act, oop_check.actions);
        assert_eq!(oop_check.to_act, Some(1));

        // check,check → チャンス（ターン配布）。
        let to_turn = spot.navigate(&sf, &[NavStep::Action(0), NavStep::Action(0)]).unwrap();
        eprintln!("[->turn chance] kind={} deal_cards={}", to_turn.kind, to_turn.deal_cards.len());
        assert_eq!(to_turn.kind, "chance");
        assert!(to_turn.deal_cards.len() >= 40);

        // ターンカードを1枚配る → ターンの決定ノード。
        let tc = to_turn.deal_cards[0];
        let turn = spot
            .navigate(&sf, &[NavStep::Action(0), NavStep::Action(0), NavStep::Card(tc.index())])
            .unwrap();
        eprintln!("[turn] street={} kind={} board={:?} actions={:?}", turn.street, turn.kind, turn.board, turn.actions);
        assert_eq!(turn.street, 1);
        assert_eq!(turn.kind, "decision");
        assert_eq!(turn.board.len(), 4);

        // turn check,check → river chance → river decision。
        let to_river = spot
            .navigate(&sf, &[NavStep::Action(0), NavStep::Action(0), NavStep::Card(tc.index()), NavStep::Action(0), NavStep::Action(0)])
            .unwrap();
        assert_eq!(to_river.kind, "chance");
        let rc = to_river.deal_cards[0];
        let river = spot
            .navigate(&sf, &[NavStep::Action(0), NavStep::Action(0), NavStep::Card(tc.index()), NavStep::Action(0), NavStep::Action(0), NavStep::Card(rc.index())])
            .unwrap();
        eprintln!("[river] street={} kind={} board={:?}", river.street, river.kind, river.board);
        assert_eq!(river.street, 2);
        assert_eq!(river.kind, "decision");
        assert_eq!(river.board.len(), 5);
        // 到達重み: ターンカード tc を含むコンボは reach 0。
        let combos = FlopSpot::enumerate_combos(board);
        for (i, &(a, b)) in combos.iter().enumerate() {
            if a == tc || b == tc || a == rc || b == rc {
                assert_eq!(river.reach[i], 0.0, "blocked combo should have 0 reach");
            }
        }
        eprintln!("nav_smoke OK");
    }

    /// 学習(train)のみの所要時間を計測（value_expl を含めない純粋な反復コスト）。
    #[test]
    #[ignore = "学習速度の計測。明示実行"]
    fn train_speed() {
        let board = [
            Card::from_str("Jh").unwrap(),
            Card::from_str("Ts").unwrap(),
            Card::from_str("9c").unwrap(),
        ];
        let n = FlopSpot::enumerate_combos(board).len();
        // メモリ最小化のため最小構成（ベット1種・レイズ/オールインなし＝決定ノード少）。
        let cfg = BetConfig {
            bet_fractions: vec![0.5],
            raise_fractions: vec![],
            commit_spr: 1.0,
            allow_allin: false,
        };
        let spot = FlopSpot::new(board, 5.0, 97.5, vec![1.0; n], vec![1.0; n], cfg.clone(), cfg);
        let iters = 3usize;
        let t = Instant::now();
        let _ = spot.train(iters, None);
        let per = t.elapsed().as_secs_f64() / iters as f64;
        eprintln!(
            "[train] {iters} iters: {:?} (~{per:.3}s/iter → 200iter≈{:.0}s)",
            t.elapsed(),
            per * 200.0
        );
    }
}
