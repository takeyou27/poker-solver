//! プリフロップの戦略単位＝169 種のスターティングハンド。
//!
//! プリフロップでは具体的なスート（4枚どれか）を区別する必要がなく、
//! 「ペア / スーテッド / オフスート」と2つのランクだけで戦略が決まる。
//! 1,326 コンボはこの 169 種へ集約され、各種のコンボ数で重み付けする。

use std::fmt;

use crate::card::{Card, Rank};

/// スターティングハンドの種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandClass {
    /// ポケットペア（例: `AA`）。
    Pair,
    /// スーテッド（例: `AKs`）。
    Suited,
    /// オフスート（例: `AKo`）。
    Offsuit,
}

impl HandClass {
    /// この種別1つあたりのコンボ数（ペア=6、スーテッド=4、オフスート=12）。
    #[must_use]
    pub const fn combos(self) -> u8 {
        match self {
            HandClass::Pair => 6,
            HandClass::Suited => 4,
            HandClass::Offsuit => 12,
        }
    }
}

/// 戦略単位としてのスターティングハンド。`high >= low` を常に満たす
/// （ペアは `high == low`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StartingHand {
    high: Rank,
    low: Rank,
    class: HandClass,
}

impl StartingHand {
    /// 戦略単位の総数（13 ペア + 78 スーテッド + 78 オフスート）。
    pub const COUNT: usize = 169;

    /// ポケットペアを生成する。
    #[must_use]
    pub const fn pair(rank: Rank) -> Self {
        Self {
            high: rank,
            low: rank,
            class: HandClass::Pair,
        }
    }

    /// スーテッドハンドを生成する。同ランクなら（スーテッド不可のため）`None`。
    #[must_use]
    pub fn suited(a: Rank, b: Rank) -> Option<Self> {
        Self::two_card(a, b, HandClass::Suited)
    }

    /// オフスートハンドを生成する。同ランクなら `None`。
    #[must_use]
    pub fn offsuit(a: Rank, b: Rank) -> Option<Self> {
        Self::two_card(a, b, HandClass::Offsuit)
    }

    fn two_card(a: Rank, b: Rank, class: HandClass) -> Option<Self> {
        if a == b {
            return None;
        }
        let (high, low) = if a > b { (a, b) } else { (b, a) };
        Some(Self { high, low, class })
    }

    /// 具体的な2枚から戦略単位（クラス）を判定する。
    /// 同ランク→ペア、同スート→スーテッド、それ以外→オフスート。
    #[must_use]
    pub fn from_cards(a: Card, b: Card) -> Self {
        let (ra, rb) = (a.rank(), b.rank());
        if ra == rb {
            return Self::pair(ra);
        }
        let (high, low) = if ra > rb { (ra, rb) } else { (rb, ra) };
        let class = if a.suit() == b.suit() {
            HandClass::Suited
        } else {
            HandClass::Offsuit
        };
        Self { high, low, class }
    }

    /// 高い方のランク。
    #[must_use]
    pub const fn high(self) -> Rank {
        self.high
    }

    /// 低い方のランク（ペアでは high と同じ）。
    #[must_use]
    pub const fn low(self) -> Rank {
        self.low
    }

    /// 種別。
    #[must_use]
    pub const fn class(self) -> HandClass {
        self.class
    }

    /// このハンドが占めるコンボ数。
    #[must_use]
    pub const fn combos(self) -> u8 {
        self.class.combos()
    }

    /// 169 種すべてを生成する。標準的なレンジ表に合わせ、
    /// 対角=ペア・上三角=スーテッド・下三角=オフスートの順で並ぶ。
    #[must_use]
    pub fn all() -> Vec<StartingHand> {
        // `Rank::ALL` は昇順なので i < j ⇔ a < b。フィールドを直接構築することで
        // Option を経由せず（= パニック経路を作らず）正規化済みの値を得る。
        let mut hands = Vec::with_capacity(Self::COUNT);
        for (i, &a) in Rank::ALL.iter().enumerate() {
            for (j, &b) in Rank::ALL.iter().enumerate() {
                let hand = match i.cmp(&j) {
                    std::cmp::Ordering::Equal => StartingHand::pair(a),
                    // 上三角: b が高ランク → スーテッド
                    std::cmp::Ordering::Less => Self {
                        high: b,
                        low: a,
                        class: HandClass::Suited,
                    },
                    // 下三角: a が高ランク → オフスート
                    std::cmp::Ordering::Greater => Self {
                        high: a,
                        low: b,
                        class: HandClass::Offsuit,
                    },
                };
                hands.push(hand);
            }
        }
        hands
    }
}

impl fmt::Display for StartingHand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (h, l) = (self.high.to_char(), self.low.to_char());
        match self.class {
            HandClass::Pair => write!(f, "{h}{l}"),
            HandClass::Suited => write!(f, "{h}{l}s"),
            HandClass::Offsuit => write!(f, "{h}{l}o"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_has_169_unique_hands() {
        let all = StartingHand::all();
        assert_eq!(all.len(), StartingHand::COUNT);
        let unique: HashSet<_> = all.iter().copied().collect();
        assert_eq!(unique.len(), StartingHand::COUNT, "hands must be unique");
    }

    #[test]
    fn combos_sum_to_full_deck() {
        let total: u32 = StartingHand::all()
            .iter()
            .map(|h| u32::from(h.combos()))
            .sum();
        assert_eq!(total, 1326, "13*6 + 78*4 + 78*12 == 1326");
    }

    #[test]
    fn class_counts_match() {
        let all = StartingHand::all();
        let pairs = all.iter().filter(|h| h.class() == HandClass::Pair).count();
        let suited = all
            .iter()
            .filter(|h| h.class() == HandClass::Suited)
            .count();
        let offsuit = all
            .iter()
            .filter(|h| h.class() == HandClass::Offsuit)
            .count();
        assert_eq!(pairs, 13);
        assert_eq!(suited, 78);
        assert_eq!(offsuit, 78);
    }

    #[test]
    fn suited_offsuit_reject_pairs() {
        assert_eq!(StartingHand::suited(Rank::Ace, Rank::Ace), None);
        assert_eq!(StartingHand::offsuit(Rank::Five, Rank::Five), None);
    }

    #[test]
    fn high_low_normalized() {
        let h = StartingHand::suited(Rank::Two, Rank::Ace).unwrap();
        assert_eq!(h.high(), Rank::Ace);
        assert_eq!(h.low(), Rank::Two);
    }

    #[test]
    fn display_format() {
        assert_eq!(StartingHand::pair(Rank::Ace).to_string(), "AA");
        assert_eq!(
            StartingHand::suited(Rank::Ace, Rank::King)
                .unwrap()
                .to_string(),
            "AKs"
        );
        assert_eq!(
            StartingHand::offsuit(Rank::Seven, Rank::Two)
                .unwrap()
                .to_string(),
            "72o"
        );
    }
}
