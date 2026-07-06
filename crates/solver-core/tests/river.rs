//! river サブゲームソルバー（vectorized CFR）の検証。
//!
//! - A: 強制チェックダウン（ベットなし）で、ゲーム価値が決定的にポットへ一致
//! - B: 実スポットで exploitability が 0 に収束（独立な best-response で測定）
//! - C: 検証済みスカラー `Game` ソルバー（Kuhn で検証済み）との独立クロスチェック。
//!   同一スポットを別実装で解き、ゲーム価値の一致を確認（モデル＝利得/木の正しさを担保）

use solver_core::card::Card;
use solver_core::eval::evaluate;
use solver_core::{BetConfig, Game, RiverSpot, Solver};
use std::str::FromStr;
use std::time::Instant;

/// レイズ・all-in なしの単純ベット木設定（スカラー Game とのクロスチェック用）。
fn no_raise(bet_fractions: Vec<f64>) -> BetConfig {
    BetConfig {
        bet_fractions,
        raise_fractions: vec![],
        commit_spr: 1.0,
        allow_allin: false,
    }
}

fn card(s: &str) -> Card {
    Card::from_str(s).unwrap()
}

fn board(s: &str) -> [Card; 5] {
    let v: Vec<Card> = s.split_whitespace().map(card).collect();
    [v[0], v[1], v[2], v[3], v[4]]
}

fn mask_of(a: Card, b: Card) -> u64 {
    (1u64 << a.index()) | (1u64 << b.index())
}

fn combo_idx(pairs: &[(Card, Card)], a: &str, b: &str) -> usize {
    let m = mask_of(card(a), card(b));
    pairs
        .iter()
        .position(|&(x, y)| mask_of(x, y) == m)
        .expect("combo not found (on board?)")
}

fn range_from(pairs: &[(Card, Card)], hands: &[(&str, &str)]) -> Vec<f64> {
    let mut r = vec![0.0; pairs.len()];
    for &(a, b) in hands {
        r[combo_idx(pairs, a, b)] = 1.0;
    }
    r
}

#[test]
fn forced_checkdown_value_is_pot() {
    // ベットなし（bet_fractions 空）→ check-check 強制。p0 が勝つ単一コンボ同士。
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    // p0: AsAc → ボード Ah とでスリーエース。p1: 3s4s → エースハイ。
    let r0 = range_from(&pairs, &[("As", "Ac")]);
    let r1 = range_from(&pairs, &[("3s", "4s")]);
    let spot = RiverSpot::new(b, 10.0, 100.0, r0, r1, no_raise(vec![]));
    let sol = spot.solve(2_000);
    assert!(
        (sol.game_value - 10.0).abs() < 1e-9,
        "p0 should scoop the pot: value {}",
        sol.game_value
    );
    assert!(sol.exploitability.abs() < 1e-9, "no decisions → 0 expl");
}

#[test]
fn realistic_spot_converges() {
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    // p0(OOP): いくつかのブラフキャッチャー/中位役。p1(IP): 強弱混合。
    let r0 = range_from(
        &pairs,
        &[("Kh", "Kd"), ("Qc", "Qd"), ("Th", "Td"), ("8c", "8d")],
    );
    let r1 = range_from(
        &pairs,
        &[("Ad", "Kc"), ("Ac", "Qs"), ("5c", "5d"), ("6h", "6d")],
    );
    let spot = RiverSpot::new(b, 10.0, 100.0, r0, r1, no_raise(vec![0.75]));
    let sol = spot.solve(2_000);
    assert!(
        sol.exploitability < 1e-2,
        "river exploitability too high: {}",
        sol.exploitability
    );
}

#[test]
fn raise_tree_converges() {
    // レイズ＋all-in＋commit を含む木でも均衡へ収束すること（独立 BR で測定）。
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    let r0 = range_from(
        &pairs,
        &[("Kh", "Kd"), ("Qc", "Qd"), ("Th", "Td"), ("8c", "8d")],
    );
    let r1 = range_from(
        &pairs,
        &[("Ad", "Kc"), ("Ac", "Qs"), ("5c", "5d"), ("6h", "6d")],
    );
    let cfg = BetConfig {
        bet_fractions: vec![0.75],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: true,
    };
    let spot = RiverSpot::new(b, 10.0, 40.0, r0, r1, cfg);
    let sol = spot.solve(3_000);
    // レイズ/all-in アクションが実際に木へ生成されていること。
    let root_actions = sol.actions(sol.root()).unwrap();
    assert!(root_actions.len() >= 3, "expected check + multiple bets");
    assert!(
        sol.exploitability < 1e-2,
        "raise-tree exploitability too high: {}",
        sol.exploitability
    );
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn perf_full_range() {
    // フルレンジ（ボード除く1081コンボ）同士で反復あたりの実時間を計測。
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    let full = vec![1.0; pairs.len()];
    let cfg = BetConfig {
        bet_fractions: vec![0.5, 1.0],
        raise_fractions: vec![1.0],
        commit_spr: 1.0,
        allow_allin: true,
    };
    let spot = RiverSpot::new(b, 10.0, 100.0, full.clone(), full, cfg);
    let iters: u32 = 200;
    let t0 = Instant::now();
    let sol = spot.solve(iters as usize);
    let dt = t0.elapsed();
    eprintln!(
        "full-range {} combos: {} iters in {:?} ({:?}/iter), expl={:.5}",
        sol.num_combos(),
        iters,
        dt,
        dt / iters,
        sol.exploitability
    );
}

// ---- C: スカラー Game による独立実装でのクロスチェック ----

/// river スポットをスカラー展開形ゲームとして表現（配札をチャンスで列挙）。
struct RiverGame {
    pot: f64,
    stack: f64,
    bet: Vec<f64>,
    combos: Vec<(Card, Card)>,
    strength: Vec<u32>,
    active0: Vec<usize>,
    active1: Vec<usize>,
    r0: Vec<f64>,
    r1: Vec<f64>,
    total_mass: f64,
}

#[derive(Clone)]
struct S {
    dealt: bool,
    i: usize,
    j: usize,
    term: Term,
    player: usize,
    c0: f64,
    c1: f64,
    to_call: f64,
    oop_checked: bool,
}

#[derive(Clone, PartialEq)]
enum Term {
    None,
    Showdown,
    Fold(usize),
}

impl RiverGame {
    fn new(b: [Card; 5], pot: f64, stack: f64, r0: Vec<f64>, r1: Vec<f64>, bet: Vec<f64>) -> Self {
        let combos = RiverSpot::enumerate_combos(b);
        let strength = combos
            .iter()
            .map(|&(x, y)| evaluate(&[x, y, b[0], b[1], b[2], b[3], b[4]]).raw())
            .collect();
        let active0 = (0..combos.len())
            .filter(|&i| r0[i] > 0.0)
            .collect::<Vec<_>>();
        let active1 = (0..combos.len())
            .filter(|&i| r1[i] > 0.0)
            .collect::<Vec<_>>();
        let mut total_mass = 0.0;
        for &i in &active0 {
            for &j in &active1 {
                if mask_of(combos[i].0, combos[i].1) & mask_of(combos[j].0, combos[j].1) == 0 {
                    total_mass += r0[i] * r1[j];
                }
            }
        }
        Self {
            pot,
            stack,
            bet,
            combos,
            strength,
            active0,
            active1,
            r0,
            r1,
            total_mass,
        }
    }

    fn showdown_u0(&self, s: &S) -> f64 {
        use std::cmp::Ordering;
        let (sx, sy) = (self.strength[s.i], self.strength[s.j]);
        match sx.cmp(&sy) {
            Ordering::Greater => self.pot + s.c1,
            Ordering::Less => -s.c0,
            Ordering::Equal => (self.pot + s.c1 - s.c0) / 2.0,
        }
    }
}

impl Game for RiverGame {
    type State = S;
    type Infoset = String;

    fn root(&self) -> S {
        S {
            dealt: false,
            i: 0,
            j: 0,
            term: Term::None,
            player: 0,
            c0: 0.0,
            c1: 0.0,
            to_call: 0.0,
            oop_checked: false,
        }
    }

    fn is_chance(&self, s: &S) -> bool {
        !s.dealt
    }

    fn chance_outcomes(&self, _s: &S) -> Vec<(S, f64)> {
        let mut out = Vec::new();
        for &i in &self.active0 {
            for &j in &self.active1 {
                if mask_of(self.combos[i].0, self.combos[i].1)
                    & mask_of(self.combos[j].0, self.combos[j].1)
                    != 0
                {
                    continue;
                }
                let p = self.r0[i] * self.r1[j] / self.total_mass;
                out.push((
                    S {
                        dealt: true,
                        i,
                        j,
                        term: Term::None,
                        player: 0,
                        c0: 0.0,
                        c1: 0.0,
                        to_call: 0.0,
                        oop_checked: false,
                    },
                    p,
                ));
            }
        }
        out
    }

    fn is_terminal(&self, s: &S) -> bool {
        s.dealt && s.term != Term::None
    }

    fn utility(&self, s: &S) -> f64 {
        match s.term {
            Term::Showdown => self.showdown_u0(s),
            Term::Fold(folder) => {
                if folder == 0 {
                    -s.c0
                } else {
                    self.pot + s.c1
                }
            }
            Term::None => unreachable!(),
        }
    }

    fn current_player(&self, s: &S) -> usize {
        s.player
    }

    fn infoset_key(&self, s: &S) -> String {
        let combo = if s.player == 0 { s.i } else { s.j };
        format!(
            "{combo}|{}|{}|{}|{}|{}",
            s.c0,
            s.c1,
            s.to_call,
            u8::from(s.oop_checked),
            s.player
        )
    }

    fn actions(&self, s: &S) -> Vec<S> {
        let mut out = Vec::new();
        if s.to_call == 0.0 {
            // check
            if s.player == 0 {
                out.push(S {
                    player: 1,
                    oop_checked: true,
                    ..s.clone()
                });
            } else {
                out.push(S {
                    term: Term::Showdown,
                    ..s.clone()
                });
            }
            // bets
            let pot = self.pot + s.c0 + s.c1;
            let contrib = if s.player == 0 { s.c0 } else { s.c1 };
            let remaining = self.stack - contrib;
            for &f in &self.bet {
                let b = (f * pot).min(remaining);
                if b <= 0.0 {
                    continue;
                }
                let (nc0, nc1) = if s.player == 0 {
                    (s.c0 + b, s.c1)
                } else {
                    (s.c0, s.c1 + b)
                };
                out.push(S {
                    player: 1 - s.player,
                    c0: nc0,
                    c1: nc1,
                    to_call: b,
                    ..s.clone()
                });
            }
        } else {
            // fold
            out.push(S {
                term: Term::Fold(s.player),
                ..s.clone()
            });
            // call
            let contrib = if s.player == 0 { s.c0 } else { s.c1 };
            let remaining = self.stack - contrib;
            let call = s.to_call.min(remaining);
            let (nc0, nc1) = if s.player == 0 {
                (s.c0 + call, s.c1)
            } else {
                (s.c0, s.c1 + call)
            };
            out.push(S {
                term: Term::Showdown,
                c0: nc0,
                c1: nc1,
                ..s.clone()
            });
        }
        out
    }
}

#[test]
fn cross_check_against_scalar_solver() {
    let b = board("2c 7d 9h Js Ah");
    let pairs = RiverSpot::enumerate_combos(b);
    // 小さいレンジ（各2コンボ）で総当たり exploitability を軽量に。
    let h0 = [("Kh", "Kd"), ("8c", "8d")];
    let h1 = [("Ad", "Qs"), ("5c", "5d")];
    let r0 = range_from(&pairs, &h0);
    let r1 = range_from(&pairs, &h1);
    let bet = vec![1.0];

    // 1) vectorized 解（alternating CFR+ で少ない反復で収束）
    let spot = RiverSpot::new(
        b,
        10.0,
        100.0,
        r0.clone(),
        r1.clone(),
        no_raise(bet.clone()),
    );
    let vec_sol = spot.solve(5_000);

    // 2) スカラー Game 解（独立実装、vanilla CFR なので多めに反復）
    let game = RiverGame::new(b, 10.0, 100.0, r0, r1, bet);
    let mut solver = Solver::new();
    solver.train(&game, 50_000);
    let scalar_value = solver.expected_value(&game);
    let scalar_expl = solver.exploitability_brute_force(&game);

    eprintln!(
        "vectorized: value={:.5} expl={:.6} | scalar: value={:.5} expl={:.6}",
        vec_sol.game_value, vec_sol.exploitability, scalar_value, scalar_expl
    );

    // 両者とも均衡に収束し、ゼロサムのゲーム価値（一意）が一致するはず。
    // exploitability の閾値はポット(=10)相対で約 0.1%。
    assert!(
        vec_sol.exploitability < 1e-2,
        "vec expl {}",
        vec_sol.exploitability
    );
    assert!(scalar_expl < 1e-2, "scalar expl {scalar_expl}");
    assert!(
        (vec_sol.game_value - scalar_value).abs() < 1e-2,
        "value mismatch: vec {} vs scalar {}",
        vec_sol.game_value,
        scalar_value
    );
}
