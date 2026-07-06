import type {
  FlopProgress,
  FlopResponse,
  HuResponse,
  NodeResponse,
  PfNodeResponse,
  SpotInfo,
} from "./types";

// dev では Vite が /api を :7878 にプロキシ、本番は同一オリジン配信。
async function getJson<T>(path: string): Promise<T> {
  const res = await fetch(path);
  if (!res.ok) {
    throw new Error(`${path} → HTTP ${res.status}`);
  }
  return (await res.json()) as T;
}

export function fetchHu(): Promise<HuResponse> {
  return getJson<HuResponse>(`/api/preflop/hu`);
}

/** board は "Js,Th,9c" 形式、scenario は "srp"|"3bet"|"4bet"。フロップ解。 */
export function fetchFlop(board: string, scenario: string): Promise<FlopResponse> {
  return getJson<FlopResponse>(`/api/flop?board=${board}&scenario=${scenario}`);
}

/** フロップ解の進捗を取得（解いている間のみ running=true）。 */
export function fetchFlopProgress(board: string): Promise<FlopProgress> {
  return getJson<FlopProgress>(`/api/flop/progress?board=${board}`);
}

/**
 * ストリート横断ノード戦略。`board`="Js,Th,9c"、`scenario`、`line`="a0,a0,2c,a1"
 * （`a<i>`=アクション i、それ以外=配るカード）。フロップは1回解いて木をキャッシュ、
 * ターン/リバーは木の走査で即応答。
 */
export function fetchNode(board: string, spotId: number, line: string): Promise<NodeResponse> {
  const q = line ? `&line=${line}` : "";
  return getJson<NodeResponse>(`/api/node?board=${board}&spot=${spotId}${q}`);
}

/** 6max ポストフロップ局面の一覧（マッチアップ選択用）。 */
export function fetchSpots(): Promise<SpotInfo[]> {
  return getJson<SpotInfo[]>(`/api/spots`);
}

/** プリフロ・ノード戦略。`line`="0,0,0,1,0,1"（アクション index 列・空でルート=UTG）。 */
export function fetchPf6Node(line: string): Promise<PfNodeResponse> {
  const q = line ? `?line=${line}` : "";
  return getJson<PfNodeResponse>(`/api/preflop6/node${q}`);
}
