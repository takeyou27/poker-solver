// レンジ表の共有ロジック。

export const RANKS = ["A", "K", "Q", "J", "T", "9", "8", "7", "6", "5", "4", "3", "2"];

/** GTO Wizard 準拠のアクション色（RGB）。 */
export const COLORS = {
  allin: "127,29,29", // 濃赤
  raise: "224,49,49", // 赤
  call: "34,160,84", // 緑
  fold: "37,99,235", // 青
} as const;

/** (row, col) → サーバの hand 文字列（"AA" / "AKs" / "AKo"）。 */
export function cellLabel(i: number, j: number): string {
  const a = RANKS[i];
  const b = RANKS[j];
  if (i === j) return a + a; // ペア
  if (i < j) return a + b + "s"; // 上三角 = スーテッド（高い方が先）
  return b + a + "o"; // 下三角 = オフスート
}

/** そのハンドクラスのコンボ数（ペア6・スーテッド4・オフスート12）。 */
export function comboCount(label: string): number {
  if (label.length === 2) return 6;
  return label.endsWith("s") ? 4 : 12;
}

export const TOTAL_COMBOS = 1326;

export interface ActionDef {
  key: string;
  label: string;
  rgb: string;
}

/** hand → {actionKey: freq(0..1)} */
export type HandFreqs = Record<string, Record<string, number>>;

/** 各アクションのレンジ全体に対する combos と割合を集計。 */
export function actionTotals(
  handFreqs: HandFreqs,
  actions: ActionDef[],
): Record<string, { combos: number; pct: number }> {
  const out: Record<string, { combos: number; pct: number }> = {};
  for (const a of actions) out[a.key] = { combos: 0, pct: 0 };
  for (const [hand, freqs] of Object.entries(handFreqs)) {
    const c = comboCount(hand);
    for (const a of actions) {
      out[a.key].combos += (freqs[a.key] ?? 0) * c;
    }
  }
  for (const a of actions) out[a.key].pct = (out[a.key].combos / TOTAL_COMBOS) * 100;
  return out;
}
