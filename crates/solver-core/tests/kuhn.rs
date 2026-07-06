//! Kuhn ポーカーでの CFR 収束検証。
//!
//! Kuhn ポーカー（3枚 J<Q<K、各1枚配布、アンティ1）は手計算で均衡が知られている
//! 最小級の不完全情報ゲーム。CFR コアの正しさを担保する定番ハーネスとして使う。
//!
//! 検証する事実:
//! - 平均戦略プロファイルの **exploitability が 0 に収束**する
//! - 先手（プレイヤー0）の **ゲーム価値が -1/18** に近づく
//! - 既知の均衡制約（K は常にコール/ベット、J はベットへ常にフォールド、
//!   Q は先手で原則チェック、ブラフ比 1:3）を満たす
//!
//! インフォセットキーは `"<自分のカード><公開履歴>"`（例: `"K"`, `"Jb"`, `"Qpb"`）。
//! 履歴の文字は p=パス/チェック/フォールド、b=ベット/コール。

use solver_core::{Game, Solver};

/// カード: 0=J, 1=Q, 2=K。
const CARD_CHARS: [char; 3] = ['J', 'Q', 'K'];

#[derive(Clone)]
struct KuhnState {
    /// 配布前は `None`。配布後は [プレイヤー0の札, プレイヤー1の札]。
    cards: Option<[u8; 2]>,
    /// ベッティング履歴（"", "p", "b", "pb", ...）。
    history: String,
}

struct KuhnPoker;

impl KuhnPoker {
    fn is_terminal_history(h: &str) -> bool {
        matches!(h, "pp" | "bp" | "bb" | "pbp" | "pbb")
    }
}

impl Game for KuhnPoker {
    type State = KuhnState;
    type Infoset = String;

    fn root(&self) -> Self::State {
        KuhnState {
            cards: None,
            history: String::new(),
        }
    }

    fn is_chance(&self, state: &Self::State) -> bool {
        state.cards.is_none()
    }

    fn chance_outcomes(&self, _state: &Self::State) -> Vec<(Self::State, f64)> {
        // 3×2 = 6 通りの相異なる配布、各 1/6。
        let mut out = Vec::with_capacity(6);
        for c0 in 0..3u8 {
            for c1 in 0..3u8 {
                if c0 != c1 {
                    out.push((
                        KuhnState {
                            cards: Some([c0, c1]),
                            history: String::new(),
                        },
                        1.0 / 6.0,
                    ));
                }
            }
        }
        out
    }

    fn is_terminal(&self, state: &Self::State) -> bool {
        state.cards.is_some() && Self::is_terminal_history(&state.history)
    }

    fn utility(&self, state: &Self::State) -> f64 {
        let cards = state.cards.expect("terminal implies dealt");
        let win0 = cards[0] > cards[1];
        match state.history.as_str() {
            // ショーダウン（ベットなし、各アンティ1）
            "pp" => {
                if win0 {
                    1.0
                } else {
                    -1.0
                }
            }
            // プレイヤー1がフォールド → プレイヤー0が相手アンティを得る
            "bp" => 1.0,
            // プレイヤー0がフォールド
            "pbp" => -1.0,
            // ショーダウン（双方ベット、各2）
            "bb" | "pbb" => {
                if win0 {
                    2.0
                } else {
                    -2.0
                }
            }
            other => unreachable!("non-terminal history: {other}"),
        }
    }

    fn current_player(&self, state: &Self::State) -> usize {
        state.history.len() % 2
    }

    fn infoset_key(&self, state: &Self::State) -> Self::Infoset {
        let cards = state.cards.expect("decision implies dealt");
        let player = self.current_player(state);
        let card_char = CARD_CHARS[cards[player] as usize];
        format!("{card_char}{}", state.history)
    }

    fn actions(&self, state: &Self::State) -> Vec<Self::State> {
        // 固定順 [p, b]（パス/チェック/フォールド, ベット/コール）。
        ['p', 'b']
            .into_iter()
            .map(|c| {
                let mut history = state.history.clone();
                history.push(c);
                KuhnState {
                    cards: state.cards,
                    history,
                }
            })
            .collect()
    }
}

/// 学習済みソルバーを返すヘルパー。
fn train(iterations: usize) -> Solver<KuhnPoker> {
    let mut solver = Solver::new();
    solver.train(&KuhnPoker, iterations);
    solver
}

#[test]
fn discovers_all_infosets() {
    let solver = train(10_000);
    // 各プレイヤー 6 インフォセット → 計 12。
    assert_eq!(solver.infoset_count(), 12);
}

#[test]
fn exploitability_converges_to_zero() {
    let solver = train(300_000);
    let expl = solver.exploitability_brute_force(&KuhnPoker);
    eprintln!("kuhn exploitability after 300k iters = {expl:.6}");
    assert!(expl < 1e-2, "exploitability too high: {expl}");
}

#[test]
fn game_value_is_minus_one_eighteenth() {
    let solver = train(300_000);
    let value = solver.expected_value(&KuhnPoker);
    let expected = -1.0 / 18.0;
    eprintln!("kuhn game value = {value:.6} (exact -1/18 = {expected:.6})");
    assert!(
        (value - expected).abs() < 1e-2,
        "value {value}, expected {expected}"
    );
}

#[test]
fn equilibrium_strategy_constraints() {
    let solver = train(300_000);
    // actions 順は [p(=index0), b(=index1)]。
    let bet = |key: &str| solver.average_strategy(&key.to_string()).unwrap()[1];

    // 先手（履歴 ""）: Q は原則チェック、ブラフ比 K = 3×J。
    let bet_j = bet("J");
    let bet_q = bet("Q");
    let bet_k = bet("K");
    assert!(bet_q < 0.05, "Q should rarely bet first: {bet_q}");
    assert!(
        (bet_k - 3.0 * bet_j).abs() < 0.05,
        "bluff ratio off: betK={bet_k}, betJ={bet_j}"
    );

    // ベットに直面（履歴 "b", プレイヤー1）: K はコール、J はフォールド。
    assert!(bet("Kb") > 0.95, "K must call a bet: {}", bet("Kb"));
    assert!(bet("Jb") < 0.05, "J must fold to a bet: {}", bet("Jb"));

    // チェックに対して（履歴 "p", プレイヤー1）: K はバリューベット。
    assert!(bet("Kp") > 0.95, "K must bet after a check: {}", bet("Kp"));
}
