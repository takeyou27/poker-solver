// API レスポンス → 表示モデル（NodeView）への変換。
// grid: クラス→{到達重み, 戦略}。comboStrat: コンボ→戦略（フロップのみ／プリフロは undefined）。

import { ACTCOL, actionColor, classOf, comboKey } from "./deck";
import type { FlopResponse, HuResponse, NodeResponse, PfNodeResponse } from "./types";

export interface ActionDef {
  key: string;
  label: string;
  rgb: string;
}

export interface NodeView {
  actions: ActionDef[];
  grid: Map<string, { weight: number; strat: number[] }>;
  /** コンボ単位の戦略（フロップ）。プリフロは undefined（全コンボ＝クラス戦略）。 */
  comboStrat?: Map<string, number[]>;
  sampleH: string;
}

/** SB 初手（fold/limp/raise）。全ハンド到達（weight=1）。 */
export function sbView(hu: HuResponse): NodeView {
  const actions: ActionDef[] = [
    { key: "raise", label: "Raise 2.5", rgb: ACTCOL.bet },
    { key: "limp", label: "Limp", rgb: ACTCOL.call },
    { key: "fold", label: "Fold", rgb: ACTCOL.fold },
  ];
  const grid = new Map<string, { weight: number; strat: number[] }>();
  for (const h of hu.hands) {
    grid.set(h.hand, { weight: 1, strat: [h.open, h.limp, Math.max(0, 1 - h.open - h.limp)] });
  }
  return { actions, grid, sampleH: "A5s" };
}

/** BB vs Open（fold/call/3bet）。全ハンド到達（weight=1）。 */
export function bbView(hu: HuResponse): NodeView {
  const actions: ActionDef[] = [
    { key: "3bet", label: "3bet 13.5", rgb: ACTCOL.bet },
    { key: "call", label: "Call", rgb: ACTCOL.call },
    { key: "fold", label: "Fold", rgb: ACTCOL.fold },
  ];
  const grid = new Map<string, { weight: number; strat: number[] }>();
  for (const h of hu.hands) {
    grid.set(h.hand, {
      weight: 1,
      strat: [h.threeBet, h.call, Math.max(0, 1 - h.threeBet - h.call)],
    });
  }
  return { actions, grid, sampleH: "KQs" };
}

/** プリフロ決定ノード（/api/preflop6/node）→ 表示モデル。クラスは h=ラベル, w=重み, s=戦略。 */
export function nodeView6(pf: PfNodeResponse): NodeView {
  const actions: ActionDef[] = pf.actions.map((label, k) => ({
    key: String(k),
    label,
    rgb: actionColor(label),
  }));
  const grid = new Map<string, { weight: number; strat: number[] }>();
  let best = "";
  let bestw = -1;
  for (const cl of pf.classes) {
    grid.set(cl.h, { weight: cl.w, strat: cl.s });
    if (cl.w > bestw) {
      bestw = cl.w;
      best = cl.h;
    }
  }
  return { actions, grid, sampleH: best || "AKs" };
}

/**
 * ストリート横断ノード（/api/node の決定ノード）→ 表示モデル。
 * 到達重み w でコンボをクラス集計（戦略は w 加重平均、セル高さは最大クラス比で 0..1 正規化）。
 */
export function nodeView(node: NodeResponse): NodeView {
  const actions: ActionDef[] = node.actions.map((label, k) => ({
    key: String(k),
    label,
    rgb: actionColor(label),
  }));
  const na = actions.length;

  const comboStrat = new Map<string, number[]>();
  const acc = new Map<string, { sum: number[]; wsum: number }>();
  for (const cb of node.combos) {
    if (cb.s.length > 0) comboStrat.set(comboKey(cb.c[0], cb.c[1]), cb.s);
    const cls = classOf(cb.c[0], cb.c[1]);
    const a = acc.get(cls) ?? { sum: Array(na).fill(0), wsum: 0 };
    for (let i = 0; i < na; i++) a.sum[i] += (cb.s[i] ?? 0) * cb.w;
    a.wsum += cb.w;
    acc.set(cls, a);
  }

  let maxw = 0;
  for (const [, a] of acc) if (a.wsum > maxw) maxw = a.wsum;

  const grid = new Map<string, { weight: number; strat: number[] }>();
  let best = "";
  let bestw = -1;
  for (const [cls, a] of acc) {
    const strat = a.wsum > 0 ? a.sum.map((x) => x / a.wsum) : Array(na).fill(0);
    const weight = maxw > 0 ? a.wsum / maxw : 0;
    grid.set(cls, { weight, strat });
    if (a.wsum > bestw) {
      bestw = a.wsum;
      best = cls;
    }
  }

  return { actions, grid, comboStrat, sampleH: best || "A8s" };
}

/** フロップ BB ノード（OOP 先手）。到達重み = プリフロの BB call 頻度。 */
export function flopView(hu: HuResponse, flop: FlopResponse): NodeView {
  const actions: ActionDef[] = flop.actions.map((label, k) => ({
    key: String(k),
    label,
    rgb: actionColor(label),
  }));
  const na = actions.length;

  // プリフロ到達（BB call）をクラス別に。
  const reach = new Map<string, number>();
  for (const h of hu.hands) reach.set(h.hand, h.call);

  // コンボ戦略マップ＋クラス集計。
  const comboStrat = new Map<string, number[]>();
  const acc = new Map<string, { sum: number[]; n: number }>();
  for (const cb of flop.combos) {
    comboStrat.set(comboKey(cb.c[0], cb.c[1]), cb.s);
    const cls = classOf(cb.c[0], cb.c[1]);
    const a = acc.get(cls) ?? { sum: Array(na).fill(0), n: 0 };
    for (let i = 0; i < na; i++) a.sum[i] += cb.s[i] ?? 0;
    a.n += 1;
    acc.set(cls, a);
  }

  const grid = new Map<string, { weight: number; strat: number[] }>();
  for (const [cls, a] of acc) {
    const strat = a.n > 0 ? a.sum.map((x) => x / a.n) : Array(na).fill(0);
    grid.set(cls, { weight: reach.get(cls) ?? 0, strat });
  }

  return { actions, grid, comboStrat, sampleH: "A8s" };
}
