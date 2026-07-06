//! 軽量ポーカーソルバーのコア（ドメイン型とソルバーエンジン）。
//!
//! 構成:
//! - 基盤：[`card`] / [`hand`] / [`eval`] / [`equity`] / [`cfr`]（Kuhn 検証済みの汎用 CFR）
//! - ポストフロップ：[`river`] / [`turn`] / [`flop`]（レンジ対レンジ vectorized CFR+、
//!   チャンス並列、O(n) ショーダウン）。共有部品は [`betting`] / [`showdown`] / [`vcfr`]
//! - 抽象化：[`iso`]（スート同型・フロップ1755）/ [`bucket`]（強度バケット＋精度実測）
//! - プリフロ：[`preflop`]（CFR+ エンジン、現状 push/fold で検証）
//!
//! 次段：プリフロ 100bb フルツリー ＋ postflop backed-up EV 接続（後退帰納）。

pub mod betting;
pub mod blueprint;
pub mod bucket;
pub mod card;
pub mod cfr;
pub mod equity;
pub mod eval;
pub mod flop;
pub mod hand;
pub mod iso;
pub mod preflop;
pub mod preflop6;
pub mod river;
mod showdown;
pub mod turn;
mod vcfr;

pub use betting::{Action, BetConfig};
pub use blueprint::FlopBlueprint;
pub use card::{Card, Rank, Suit};
pub use cfr::{Game, Solver};
pub use equity::hand_vs_hand;
pub use eval::{Category, HandRank, evaluate};
pub use flop::{FlopSolution, FlopSpot, FlopStrategy, NavStep, NodeView, SolvedFlop};
pub use hand::{HandClass, StartingHand};
pub use preflop::{HuPreflop, HuPreflopSolution, PushFold, PushFoldSolution};
pub use preflop6::{PfNodeView, SixMaxPreflop, SixMaxSolution, Spot6, SEAT_NAMES};
pub use river::{BucketMetrics, RiverSolution, RiverSpot};
pub use turn::{TurnSolution, TurnSpot};
