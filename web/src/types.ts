// API レスポンス型（server.rs の JSON と一致）。

/** 100bb HU プリフロの1ハンド分。 */
export interface HuHand {
  hand: string;
  open: number; // SB オープン頻度
  limp: number; // SB リンプ頻度
  call: number; // BB コール頻度（オープンに直面）
  threeBet: number; // BB 3bet 頻度
}

export interface HuResponse {
  openFreq: number;
  gameValue: number;
  exploitability: number;
  hands: HuHand[];
}

/** フロップ解の1コンボ分（c=2枚, s=アクション戦略）。 */
export interface FlopCombo {
  c: [string, string];
  s: number[];
}

export interface FlopResponse {
  board: string[];
  actions: string[];
  combos: FlopCombo[];
}

/** フロップ解の進捗（/api/flop/progress）。 */
export interface FlopProgress {
  current: number;
  total: number;
  running: boolean;
}

/** ノードナビゲーションの1コンボ（c=2枚, s=戦略, w=到達重み）。 */
export interface NodeCombo {
  c: [string, string];
  s: number[];
  w: number;
}

/** 6max ポストフロップ局面（/api/spots の1件）。 */
export interface SpotInfo {
  id: number;
  opener: string;
  defender: string;
  oop: string; // OOP のポジション名
  ip: string; // IP のポジション名
  level: string; // "srp" | "3bet" | "4bet"
  pot: number;
  stack: number;
}

/** プリフロ・ノードの1クラス（h=ハンド, w=到達重み, s=戦略）。 */
export interface PfClass {
  h: string;
  w: number;
  s: number[];
}

/** /api/preflop6/node のレスポンス（プリフロ・ブレッドクラム連鎖用）。 */
export interface PfNodeResponse {
  kind: "decision" | "flop" | "end";
  seat: string | null; // decision: 手番のポジション名
  stack: number; // decision: 手番席の残スタック
  actions: string[];
  classes: PfClass[]; // decision: 169クラスの戦略
  spotId: number | null; // flop: 突入する局面 id
  note: string; // end: 終了理由
}

/** /api/node のレスポンス（ストリート横断ノード）。 */
export interface NodeResponse {
  street: number; // 0 flop, 1 turn, 2 river
  board: string[];
  pot: number;
  stack: number; // 手番プレイヤーの残スタック
  kind: "decision" | "chance" | "showdown" | "fold";
  toAct: number | null; // 0=OOP(BB), 1=IP(SB)
  actions: string[];
  dealCards: string[];
  combos: NodeCombo[];
}
