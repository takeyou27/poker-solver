// カード表記・4色・レンジ表ヘルパー（モック仕様の移植）。

export const RANKS = ["A", "K", "Q", "J", "T", "9", "8", "7", "6", "5", "4", "3", "2"];

/** アクション色（RGB文字列）。Bet/Raise=赤, Call/Check=緑, Fold=青, Allin=濃赤。 */
export const ACTCOL = {
  bet: "224,49,49",
  call: "58,160,90",
  fold: "42,107,214",
  allin: "140,30,30",
} as const;

/** アクションラベル → 色（RGB文字列）。 */
export function actionColor(label: string): string {
  if (label.startsWith("Check") || label.startsWith("Call")) return ACTCOL.call;
  if (label.startsWith("All")) return ACTCOL.allin;
  if (label.startsWith("Fold")) return ACTCOL.fold;
  return ACTCOL.bet; // Bet / Raise / 3bet など
}

/** (row,col) → ハンドラベル（"AA"/"AKs"/"AKo"）。 */
export function cellLabel(i: number, j: number): string {
  const a = RANKS[i];
  const b = RANKS[j];
  if (i === j) return a + a;
  if (i < j) return a + b + "s";
  return b + a + "o";
}

/** ハンドクラスの総コンボ数（ペア6・スーテッド4・オフスート12）。 */
export function comboCount(label: string): number {
  if (label.length === 2) return 6;
  return label.endsWith("s") ? 4 : 12;
}

const SUIT_SYM: Record<string, string> = { s: "♠", h: "♥", d: "♦", c: "♣" };
const SUIT_CLASS: Record<string, string> = { s: "s-s", h: "s-h", d: "s-d", c: "s-c" };

/** "Js" などのカードコード → 表示用 {rank, sym, klass}。 */
export function cardParts(code: string): { rank: string; sym: string; klass: string } {
  const rank = code[0];
  const suit = code[1];
  return { rank, sym: SUIT_SYM[suit] ?? suit, klass: SUIT_CLASS[suit] ?? "s-s" };
}

/** 具体2枚 → クラスラベル（"AKs"/"AA"/"AKo"）。c は "As" 形式。 */
export function classOf(c1: string, c2: string): string {
  const r1 = c1[0];
  const r2 = c2[0];
  if (r1 === r2) return r1 + r2;
  const hi = RANKS.indexOf(r1) < RANKS.indexOf(r2) ? r1 : r2;
  const lo = hi === r1 ? r2 : r1;
  const suited = c1[1] === c2[1];
  return hi + lo + (suited ? "s" : "o");
}

/** クラスラベル → そのクラスの全スートコンボ（[c1,c2] の配列, "As" 形式）。 */
export function suitCombos(label: string): [string, string][] {
  const suits = ["s", "h", "d", "c"];
  const r1 = label[0];
  if (label.length === 2) {
    const out: [string, string][] = [];
    for (let a = 0; a < 4; a++) for (let b = a + 1; b < 4; b++) out.push([r1 + suits[a], r1 + suits[b]]);
    return out; // 6
  }
  const r2 = label[1];
  if (label.endsWith("s")) return suits.map((s) => [r1 + s, r2 + s] as [string, string]); // 4
  const out: [string, string][] = [];
  for (const s1 of suits) for (const s2 of suits) if (s1 !== s2) out.push([r1 + s1, r2 + s2]); // 12
  return out;
}

/** 2枚コンボの正規化キー（順不同）。 */
export function comboKey(c1: string, c2: string): string {
  return c1 < c2 ? c1 + c2 : c2 + c1;
}
