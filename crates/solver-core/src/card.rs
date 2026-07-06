//! カードの基本型（Rank / Suit / Card）。
//!
//! `Card` は 0..52 の単一インデックスへ詰める（`rank.index() * 4 + suit.index()`）。
//! これは将来のビット盤・同型カノニカル化・評価器との相性を考えた表現。

use std::fmt;
use std::str::FromStr;

/// カードのランク。`Two`(最弱) から `Ace`(最強) へ昇順。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Rank {
    Two = 0,
    Three,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Jack,
    Queen,
    King,
    Ace,
}

impl Rank {
    /// ランクの総数。
    pub const COUNT: usize = 13;

    /// 全ランクを昇順で並べた配列。
    pub const ALL: [Rank; Self::COUNT] = [
        Rank::Two,
        Rank::Three,
        Rank::Four,
        Rank::Five,
        Rank::Six,
        Rank::Seven,
        Rank::Eight,
        Rank::Nine,
        Rank::Ten,
        Rank::Jack,
        Rank::Queen,
        Rank::King,
        Rank::Ace,
    ];

    /// 0..13 のインデックスを返す（`Two` = 0、`Ace` = 12）。
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// インデックスからランクを復元する。範囲外なら `None`。
    #[must_use]
    pub const fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Rank::Two),
            1 => Some(Rank::Three),
            2 => Some(Rank::Four),
            3 => Some(Rank::Five),
            4 => Some(Rank::Six),
            5 => Some(Rank::Seven),
            6 => Some(Rank::Eight),
            7 => Some(Rank::Nine),
            8 => Some(Rank::Ten),
            9 => Some(Rank::Jack),
            10 => Some(Rank::Queen),
            11 => Some(Rank::King),
            12 => Some(Rank::Ace),
            _ => None,
        }
    }

    /// 表示用の1文字（`T` = Ten、`A` = Ace）。
    #[must_use]
    pub const fn to_char(self) -> char {
        match self {
            Rank::Two => '2',
            Rank::Three => '3',
            Rank::Four => '4',
            Rank::Five => '5',
            Rank::Six => '6',
            Rank::Seven => '7',
            Rank::Eight => '8',
            Rank::Nine => '9',
            Rank::Ten => 'T',
            Rank::Jack => 'J',
            Rank::Queen => 'Q',
            Rank::King => 'K',
            Rank::Ace => 'A',
        }
    }

    /// 1文字からランクを解釈する（大小文字無視）。未知の文字なら `None`。
    #[must_use]
    pub fn from_char(c: char) -> Option<Self> {
        Some(match c.to_ascii_uppercase() {
            '2' => Rank::Two,
            '3' => Rank::Three,
            '4' => Rank::Four,
            '5' => Rank::Five,
            '6' => Rank::Six,
            '7' => Rank::Seven,
            '8' => Rank::Eight,
            '9' => Rank::Nine,
            'T' => Rank::Ten,
            'J' => Rank::Jack,
            'Q' => Rank::Queen,
            'K' => Rank::King,
            'A' => Rank::Ace,
            _ => return None,
        })
    }
}

impl fmt::Display for Rank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_char().to_string())
    }
}

/// カードのスート。表示順は c/d/h/s。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Suit {
    Clubs = 0,
    Diamonds,
    Hearts,
    Spades,
}

impl Suit {
    /// スートの総数。
    pub const COUNT: usize = 4;

    /// 全スートの配列。
    pub const ALL: [Suit; Self::COUNT] = [Suit::Clubs, Suit::Diamonds, Suit::Hearts, Suit::Spades];

    /// 0..4 のインデックス。
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// インデックスからスートを復元する。範囲外なら `None`。
    #[must_use]
    pub const fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Suit::Clubs),
            1 => Some(Suit::Diamonds),
            2 => Some(Suit::Hearts),
            3 => Some(Suit::Spades),
            _ => None,
        }
    }

    /// 表示用の1文字。
    #[must_use]
    pub const fn to_char(self) -> char {
        match self {
            Suit::Clubs => 'c',
            Suit::Diamonds => 'd',
            Suit::Hearts => 'h',
            Suit::Spades => 's',
        }
    }

    /// 1文字からスートを解釈する（大小文字無視）。
    #[must_use]
    pub fn from_char(c: char) -> Option<Self> {
        Some(match c.to_ascii_lowercase() {
            'c' => Suit::Clubs,
            'd' => Suit::Diamonds,
            'h' => Suit::Hearts,
            's' => Suit::Spades,
            _ => return None,
        })
    }
}

impl fmt::Display for Suit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_char().to_string())
    }
}

/// 1枚のカード。0..52 の単一インデックスとして保持する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Card(u8);

impl Card {
    /// デッキ内のカード総数。
    pub const COUNT: usize = 52;

    /// ランクとスートからカードを生成する。
    #[must_use]
    pub const fn new(rank: Rank, suit: Suit) -> Self {
        Card(rank.index() * 4 + suit.index())
    }

    /// 0..52 のインデックス。
    #[must_use]
    pub const fn index(self) -> u8 {
        self.0
    }

    /// インデックスからカードを復元する。範囲外なら `None`。
    #[must_use]
    pub const fn from_index(index: u8) -> Option<Self> {
        if (index as usize) < Self::COUNT {
            Some(Card(index))
        } else {
            None
        }
    }

    /// このカードのランク。
    #[must_use]
    pub const fn rank(self) -> Rank {
        // index() の構成上、必ず 0..13 に収まる。
        match Rank::from_index(self.0 / 4) {
            Some(r) => r,
            None => unreachable!(),
        }
    }

    /// このカードのスート。
    #[must_use]
    pub const fn suit(self) -> Suit {
        match Suit::from_index(self.0 % 4) {
            Some(s) => s,
            None => unreachable!(),
        }
    }
}

impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.rank().to_char(), self.suit().to_char())
    }
}

/// `Card` のパースエラー。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseCardError;

impl fmt::Display for ParseCardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid card string (expected e.g. \"As\", \"Td\", \"2c\")")
    }
}

impl std::error::Error for ParseCardError {}

impl FromStr for Card {
    type Err = ParseCardError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut chars = s.chars();
        let (Some(r), Some(su), None) = (chars.next(), chars.next(), chars.next()) else {
            return Err(ParseCardError);
        };
        let rank = Rank::from_char(r).ok_or(ParseCardError)?;
        let suit = Suit::from_char(su).ok_or(ParseCardError)?;
        Ok(Card::new(rank, suit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_index_roundtrips() {
        for r in Rank::ALL {
            assert_eq!(Rank::from_index(r.index()), Some(r));
        }
        assert_eq!(Rank::from_index(13), None);
    }

    #[test]
    fn rank_ordering() {
        assert!(Rank::Two < Rank::Ace);
        assert!(Rank::King < Rank::Ace);
        assert!(Rank::Ten > Rank::Nine);
    }

    #[test]
    fn suit_index_roundtrips() {
        for s in Suit::ALL {
            assert_eq!(Suit::from_index(s.index()), Some(s));
        }
        assert_eq!(Suit::from_index(4), None);
    }

    #[test]
    fn card_index_covers_full_deck() {
        let mut seen = [false; Card::COUNT];
        for rank in Rank::ALL {
            for suit in Suit::ALL {
                let c = Card::new(rank, suit);
                assert_eq!(c.rank(), rank);
                assert_eq!(c.suit(), suit);
                let idx = c.index() as usize;
                assert!(!seen[idx], "duplicate index {idx}");
                seen[idx] = true;
            }
        }
        assert!(seen.iter().all(|&b| b), "every 0..52 index must be used");
    }

    #[test]
    fn card_index_roundtrips() {
        for i in 0..u8::try_from(Card::COUNT).expect("deck size fits in u8") {
            let c = Card::from_index(i).unwrap();
            assert_eq!(c.index(), i);
        }
        assert_eq!(Card::from_index(52), None);
    }

    #[test]
    fn card_display_and_parse_roundtrip() {
        for i in 0..u8::try_from(Card::COUNT).expect("deck size fits in u8") {
            let c = Card::from_index(i).unwrap();
            let s = c.to_string();
            assert_eq!(s.parse::<Card>().unwrap(), c, "roundtrip failed for {s}");
        }
        assert_eq!(
            "As".parse::<Card>().unwrap(),
            Card::new(Rank::Ace, Suit::Spades)
        );
        assert_eq!(
            "td".parse::<Card>().unwrap(),
            Card::new(Rank::Ten, Suit::Diamonds)
        );
    }

    #[test]
    fn card_parse_rejects_garbage() {
        assert!("".parse::<Card>().is_err());
        assert!("A".parse::<Card>().is_err());
        assert!("Ass".parse::<Card>().is_err());
        assert!("1s".parse::<Card>().is_err());
        assert!("Ax".parse::<Card>().is_err());
    }
}
