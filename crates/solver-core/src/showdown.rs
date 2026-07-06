//! 終端の反実仮想値（cfv）を O(n) で計算する共有ルーチン。
//!
//! river / turn の両ソルバーが使う。ショーダウンは「役の強さ昇順に並べた列上で
//! 勝ち/負け/引き分けの相手 reach を累積し、カード別累積でブロッカー（カード除去）を
//! 減算する」ことで `O(n)` 化する。

// 確率・カウントの f64 変換が頻出。値域は小さく精度劣化は無害。
#![allow(clippy::cast_precision_loss)]
// w/l/tie など数式の1文字名が自然なため許可。
#![allow(clippy::many_single_char_names)]

/// フォールド終端の cfv（O(n)）。各ヒーローコンボ h は、衝突しない相手 reach の総和 × `u`。
///
/// `ci[v]` はコンボ v の2枚のカードインデックス（0..52）。
pub(crate) fn fold_cfv(ci: &[[usize; 2]], opp_reach: &[f64], u: f64) -> Vec<f64> {
    let mut out = vec![0.0; ci.len()];
    fold_cfv_into(&mut out, ci, opp_reach, u);
    out
}

/// [`fold_cfv`] の割当てなし版（`out` に書き込む。長さは `ci.len()`）。
pub(crate) fn fold_cfv_into(out: &mut [f64], ci: &[[usize; 2]], opp_reach: &[f64], u: f64) {
    let mut card_total = [0.0f64; 52];
    let mut total = 0.0;
    for (v, &r) in opp_reach.iter().enumerate() {
        if r == 0.0 {
            continue;
        }
        total += r;
        card_total[ci[v][0]] += r;
        card_total[ci[v][1]] += r;
    }
    for h in 0..ci.len() {
        let c = ci[h];
        let conflict = card_total[c[0]] + card_total[c[1]] - opp_reach[h];
        out[h] = u * (total - conflict);
    }
}

/// ショーダウン終端の cfv（O(n)）。`player` 視点で勝ち額 `w`・負け額 `l`・引き分け額 `tie`。
///
/// `sorted` は役の強さ昇順に並べたコンボインデックス、`strength` はコンボごとの役の強さ。
pub(crate) fn showdown_cfv(
    ci: &[[usize; 2]],
    sorted: &[usize],
    strength: &[u32],
    opp_reach: &[f64],
    w: f64,
    l: f64,
    tie: f64,
) -> Vec<f64> {
    let mut out = vec![0.0; ci.len()];
    showdown_cfv_into(&mut out, ci, sorted, strength, opp_reach, w, l, tie);
    out
}

/// [`showdown_cfv`] の割当てなし版（`out` に書き込む。長さは `ci.len()`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn showdown_cfv_into(
    cfv: &mut [f64],
    ci: &[[usize; 2]],
    sorted: &[usize],
    strength: &[u32],
    opp_reach: &[f64],
    w: f64,
    l: f64,
    tie: f64,
) {
    let n = ci.len();
    let mut card_total = [0.0f64; 52];
    let mut total = 0.0;
    for (v, &r) in opp_reach.iter().enumerate() {
        if r == 0.0 {
            continue;
        }
        total += r;
        card_total[ci[v][0]] += r;
        card_total[ci[v][1]] += r;
    }

    let mut card_weaker = [0.0f64; 52];
    let mut weaker_sum = 0.0;
    let mut card_equal = [0.0f64; 52];

    let mut i = 0;
    while i < n {
        let s = strength[sorted[i]];
        // グループ [i, j)（同強さ）の equal 集計。
        let mut j = i;
        let mut equal_sum = 0.0;
        while j < n && strength[sorted[j]] == s {
            let v = sorted[j];
            let r = opp_reach[v];
            if r != 0.0 {
                equal_sum += r;
                card_equal[ci[v][0]] += r;
                card_equal[ci[v][1]] += r;
            }
            j += 1;
        }

        // グループ内ヒーローコンボの cfv。
        for &h in &sorted[i..j] {
            let c = ci[h];
            let rh = opp_reach[h];
            let weaker = weaker_sum - (card_weaker[c[0]] + card_weaker[c[1]]);
            let equal = equal_sum - (card_equal[c[0]] + card_equal[c[1]] - rh);
            let conflict_total = card_total[c[0]] + card_total[c[1]] - rh;
            let stronger = (total - conflict_total) - weaker - equal;
            cfv[h] = w * weaker - l * stronger + tie * equal;
        }

        // equal を weaker へ畳み込み、card_equal をリセット。
        weaker_sum += equal_sum;
        for &v in &sorted[i..j] {
            let r = opp_reach[v];
            if r != 0.0 {
                card_weaker[ci[v][0]] += r;
                card_weaker[ci[v][1]] += r;
                card_equal[ci[v][0]] = 0.0;
                card_equal[ci[v][1]] = 0.0;
            }
        }
        i = j;
    }
}

/// バケット版ショーダウン cfv（O(k)・コンボ間カード除去なし＝mean-field）。
///
/// `bsorted` は強度昇順のバケットインデックス、`bstrength` はバケット代表強度。
/// コンボ単位の `ci`/card 配列を使わない（ブロッカーは捨てる近似）。グループ化で同強度の
/// 引き分けを処理する。`opp_reach` は相手のバケット到達（長さ k）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn showdown_cfv_bucket_f32(
    cfv: &mut [f32],
    bsorted: &[usize],
    bstrength: &[u32],
    opp_reach: &[f32],
    w: f64,
    l: f64,
    tie: f64,
) {
    let k = bsorted.len();
    let mut total = 0.0f64;
    for &r in opp_reach {
        total += f64::from(r);
    }
    let mut weaker_sum = 0.0f64;
    let mut i = 0;
    while i < k {
        let s = bstrength[bsorted[i]];
        // 同強度グループ [i, j)。
        let mut j = i;
        let mut equal_sum = 0.0f64;
        while j < k && bstrength[bsorted[j]] == s {
            equal_sum += f64::from(opp_reach[bsorted[j]]);
            j += 1;
        }
        let weaker = weaker_sum;
        let stronger = total - weaker - equal_sum;
        let v = (w * weaker - l * stronger + tie * equal_sum) as f32;
        for &h in &bsorted[i..j] {
            cfv[h] = v;
        }
        weaker_sum += equal_sum;
        i = j;
    }
}

/// バケット版フォールド cfv（O(k)・カード除去なし）。各バケット = `u` × 相手総到達。
pub(crate) fn fold_cfv_bucket_f32(out: &mut [f32], opp_reach: &[f32], u: f64) {
    let mut total = 0.0f64;
    for &r in opp_reach {
        total += f64::from(r);
    }
    let v = (u * total) as f32;
    for o in out.iter_mut() {
        *o = v;
    }
}

/// [`fold_cfv_into`] の f32 入出力版（合計は f64・flop の f32 学習パス用）。
pub(crate) fn fold_cfv_into_f32(out: &mut [f32], ci: &[[usize; 2]], opp_reach: &[f32], u: f64) {
    let mut card_total = [0.0f64; 52];
    let mut total = 0.0;
    for (v, &r) in opp_reach.iter().enumerate() {
        if r == 0.0 {
            continue;
        }
        let r = f64::from(r);
        total += r;
        card_total[ci[v][0]] += r;
        card_total[ci[v][1]] += r;
    }
    for h in 0..ci.len() {
        let c = ci[h];
        let conflict = card_total[c[0]] + card_total[c[1]] - f64::from(opp_reach[h]);
        out[h] = (u * (total - conflict)) as f32;
    }
}

/// [`showdown_cfv_into`] の f32 入出力版（合計は f64・flop の f32 学習パス用）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn showdown_cfv_into_f32(
    cfv: &mut [f32],
    ci: &[[usize; 2]],
    sorted: &[usize],
    strength: &[u32],
    opp_reach: &[f32],
    w: f64,
    l: f64,
    tie: f64,
) {
    let n = ci.len();
    let mut card_total = [0.0f64; 52];
    let mut total = 0.0;
    for (v, &r) in opp_reach.iter().enumerate() {
        if r == 0.0 {
            continue;
        }
        let r = f64::from(r);
        total += r;
        card_total[ci[v][0]] += r;
        card_total[ci[v][1]] += r;
    }

    let mut card_weaker = [0.0f64; 52];
    let mut weaker_sum = 0.0;
    let mut card_equal = [0.0f64; 52];

    let mut i = 0;
    while i < n {
        let s = strength[sorted[i]];
        let mut j = i;
        let mut equal_sum = 0.0;
        while j < n && strength[sorted[j]] == s {
            let v = sorted[j];
            let r = f64::from(opp_reach[v]);
            if r != 0.0 {
                equal_sum += r;
                card_equal[ci[v][0]] += r;
                card_equal[ci[v][1]] += r;
            }
            j += 1;
        }
        for &h in &sorted[i..j] {
            let c = ci[h];
            let rh = f64::from(opp_reach[h]);
            let weaker = weaker_sum - (card_weaker[c[0]] + card_weaker[c[1]]);
            let equal = equal_sum - (card_equal[c[0]] + card_equal[c[1]] - rh);
            let conflict_total = card_total[c[0]] + card_total[c[1]] - rh;
            let stronger = (total - conflict_total) - weaker - equal;
            cfv[h] = (w * weaker - l * stronger + tie * equal) as f32;
        }
        weaker_sum += equal_sum;
        for &v in &sorted[i..j] {
            let r = f64::from(opp_reach[v]);
            if r != 0.0 {
                card_weaker[ci[v][0]] += r;
                card_weaker[ci[v][1]] += r;
                card_equal[ci[v][0]] = 0.0;
                card_equal[ci[v][1]] = 0.0;
            }
        }
        i = j;
    }
}
