//! フロップ・ブループリント（事前計算した BB フロップ戦略の保存／ロード）。
//!
//! カノニカル 1,755 フロップだけ解いて保存し（プリフロのレンジがスート対称なのでロスレス）、
//! 実行時は要求ボードをカノニカル化＋スート順列で remap して即座に戦略を返す。
//! 保存は i16 量子化（確率×10000）＝1フロップ ~7KB、全体 ~12MB と軽量。
//! 形式（LE）: "FLBP" | ver u8 | nact u8 | [len u8 + utf8]*nact | ncombos u32 | nflops u32 |
//!            (card u8 ×3 + i16×ncombos×nact)*nflops

use std::collections::HashMap;
use std::io::{self, Read, Write};

use crate::FlopSpot;
use crate::card::Card;
use crate::iso::{apply_perm, canonical_with_perm};

const MAGIC: &[u8; 4] = b"FLBP";
const QUANT: f32 = 10000.0;

fn quant(p: f32) -> i16 {
    (p.clamp(0.0, 1.0) * QUANT).round() as i16
}
fn dequant(v: i16) -> f32 {
    f32::from(v) / QUANT
}
fn mask(a: Card, b: Card) -> u64 {
    (1u64 << a.index()) | (1u64 << b.index())
}

/// メモリ上のブループリント。
#[derive(Debug)]
pub struct FlopBlueprint {
    pub actions: Vec<String>,
    pub ncombos: usize,
    /// カノニカルフロップ（カード index 昇順 3枚）→ 量子化戦略（combo×action 平坦, enumerate順）。
    flops: HashMap<[u8; 3], Vec<i16>>,
}

impl FlopBlueprint {
    #[must_use]
    pub fn new(actions: Vec<String>, ncombos: usize) -> Self {
        Self {
            actions,
            ncombos,
            flops: HashMap::new(),
        }
    }

    /// 1フロップ分（カノニカル）を追加。`strategy[combo][action]`（enumerate_combos 順）。
    pub fn insert(&mut self, canon: [Card; 3], strategy: &[Vec<f32>]) {
        let na = self.actions.len();
        let mut flat = Vec::with_capacity(self.ncombos * na);
        for row in strategy {
            for a in 0..na {
                flat.push(quant(row.get(a).copied().unwrap_or(0.0)));
            }
        }
        let key = [canon[0].index(), canon[1].index(), canon[2].index()];
        self.flops.insert(key, flat);
    }

    /// カノニカルフロップが収録済みか。
    #[must_use]
    pub fn contains(&self, canon: [Card; 3]) -> bool {
        self.flops
            .contains_key(&[canon[0].index(), canon[1].index(), canon[2].index()])
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.flops.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.flops.is_empty()
    }

    /// 要求ボードの戦略を返す（カノニカル化＋remap）。未収録なら `None`。
    /// 返り値は `strategy[combo][action]`（enumerate_combos(board) 順）。
    #[must_use]
    pub fn lookup(&self, board: [Card; 3]) -> Option<Vec<Vec<f32>>> {
        let (canon_cards, perm) = canonical_with_perm(&board);
        let key = [
            canon_cards[0].index(),
            canon_cards[1].index(),
            canon_cards[2].index(),
        ];
        let stored = self.flops.get(&key)?;
        let na = self.actions.len();
        let canon = [canon_cards[0], canon_cards[1], canon_cards[2]];

        // canon のコンボ mask → index。
        let canon_combos = FlopSpot::enumerate_combos(canon);
        let mut canon_idx = HashMap::with_capacity(canon_combos.len());
        for (i, &(a, b)) in canon_combos.iter().enumerate() {
            canon_idx.insert(mask(a, b), i);
        }

        // board のコンボを perm で canon 空間へ写し、戦略を引く。
        let board_combos = FlopSpot::enumerate_combos(board);
        let out = board_combos
            .iter()
            .map(|&(a, b)| {
                let j = canon_idx[&mask(apply_perm(a, perm), apply_perm(b, perm))];
                (0..na).map(|k| dequant(stored[j * na + k])).collect()
            })
            .collect();
        Some(out)
    }

    /// バイナリへ書き出す。
    ///
    /// # Errors
    /// I/O エラー時。
    pub fn write<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(MAGIC)?;
        w.write_all(&[1u8])?; // version
        w.write_all(&[u8::try_from(self.actions.len()).unwrap_or(0)])?;
        for a in &self.actions {
            let bytes = a.as_bytes();
            w.write_all(&[u8::try_from(bytes.len()).unwrap_or(0)])?;
            w.write_all(bytes)?;
        }
        w.write_all(&u32::try_from(self.ncombos).unwrap_or(0).to_le_bytes())?;
        w.write_all(&u32::try_from(self.flops.len()).unwrap_or(0).to_le_bytes())?;
        for (key, flat) in &self.flops {
            w.write_all(key)?;
            for &v in flat {
                w.write_all(&v.to_le_bytes())?;
            }
        }
        Ok(())
    }

    /// バイナリから読み込む。
    ///
    /// # Errors
    /// I/O エラーや形式不一致時。
    pub fn read<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "bad magic"));
        }
        let mut one = [0u8; 1];
        r.read_exact(&mut one)?; // version
        r.read_exact(&mut one)?;
        let nact = one[0] as usize;
        let mut actions = Vec::with_capacity(nact);
        for _ in 0..nact {
            r.read_exact(&mut one)?;
            let mut buf = vec![0u8; one[0] as usize];
            r.read_exact(&mut buf)?;
            actions.push(String::from_utf8_lossy(&buf).into_owned());
        }
        let mut u32buf = [0u8; 4];
        r.read_exact(&mut u32buf)?;
        let ncombos = u32::from_le_bytes(u32buf) as usize;
        r.read_exact(&mut u32buf)?;
        let nflops = u32::from_le_bytes(u32buf) as usize;

        let per = ncombos * nact;
        let mut flops = HashMap::with_capacity(nflops);
        for _ in 0..nflops {
            let mut key = [0u8; 3];
            r.read_exact(&mut key)?;
            let mut flat = Vec::with_capacity(per);
            let mut i16buf = [0u8; 2];
            for _ in 0..per {
                r.read_exact(&mut i16buf)?;
                flat.push(i16::from_le_bytes(i16buf));
            }
            flops.insert(key, flat);
        }
        Ok(Self {
            actions,
            ncombos,
            flops,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn write_read_roundtrip_and_lookup() {
        let canon = [
            Card::from_str("2c").unwrap(),
            Card::from_str("3c").unwrap(),
            Card::from_str("4c").unwrap(),
        ];
        let ncombos = FlopSpot::enumerate_combos(canon).len();
        let actions = vec!["Check".to_string(), "Bet".to_string()];
        // 各コンボに [0.3, 0.7] を入れた既知データ。
        let strat: Vec<Vec<f32>> = (0..ncombos).map(|_| vec![0.3, 0.7]).collect();
        let mut bp = FlopBlueprint::new(actions, ncombos);
        bp.insert(canon, &strat);

        let mut buf = Vec::new();
        bp.write(&mut buf).unwrap();
        let bp2 = FlopBlueprint::read(&mut buf.as_slice()).unwrap();
        assert_eq!(bp2.len(), 1);
        assert_eq!(bp2.actions, vec!["Check", "Bet"]);

        // 恒等 lookup で値が復元される（量子化誤差内）。
        let got = bp2.lookup(canon).unwrap();
        assert_eq!(got.len(), ncombos);
        for row in &got {
            assert!((row[0] - 0.3).abs() < 1.5e-4);
            assert!((row[1] - 0.7).abs() < 1.5e-4);
        }
        // 同型盤（同スート置換）でも引ける。
        let iso_board = [
            Card::from_str("2d").unwrap(),
            Card::from_str("3d").unwrap(),
            Card::from_str("4d").unwrap(),
        ];
        let got2 = bp2.lookup(iso_board).unwrap();
        assert_eq!(got2.len(), ncombos);
    }
}
