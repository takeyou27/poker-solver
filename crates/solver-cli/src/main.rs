//! 動作確認用の薄い CLI。現状はツールチェーンとコア型の疎通確認として、
//! 169 種スターティングハンドのレンジ表を標準出力に描く。
//!
//! ロードマップ段1が進むと、ここはプリフロ解の実行・レンジ表出力の入口になる。

use solver_core::{Rank, StartingHand};

fn main() {
    println!("solver — preflop MVP scaffold");
    println!("169 starting hands (rows/cols: A..2, upper=suited, lower=offsuit)\n");

    // 標準的なレンジ表に合わせて Ace を左上に。
    let ranks_desc: Vec<Rank> = Rank::ALL.iter().rev().copied().collect();
    for &row in &ranks_desc {
        for &col in &ranks_desc {
            let hand = match row.index().cmp(&col.index()) {
                std::cmp::Ordering::Equal => StartingHand::pair(row),
                // 行ランクの方が高い → 上三角 → スーテッド
                std::cmp::Ordering::Greater => StartingHand::suited(row, col).expect("row != col"),
                // 列ランクの方が高い → 下三角 → オフスート
                std::cmp::Ordering::Less => StartingHand::offsuit(row, col).expect("row != col"),
            };
            print!("{:>4}", hand.to_string());
        }
        println!();
    }

    let all = StartingHand::all();
    let combos: u32 = all.iter().map(|h| u32::from(h.combos())).sum();
    println!("\nhands = {}, combos = {combos}", all.len());
}
