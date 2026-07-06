import { useEffect, useMemo, useState, type ReactElement } from "react";
import RangeGrid from "./RangeGrid";
import RightPanel from "./RightPanel";
import CardPicker from "./CardPicker";
import { PCard } from "./cards";
import { fetchFlopProgress, fetchNode, fetchPf6Node, fetchSpots } from "./api";
import type { FlopProgress, NodeResponse, PfNodeResponse, SpotInfo } from "./types";
import { nodeView, nodeView6, type NodeView } from "./view";
import { RANKS, cardParts } from "./deck";

// GTO Wizard 風ノードストリップ：プリフロのアクション連鎖（各席 fold/raise…）をノードボックスで
// 横に並べ、誰かが call でフロップ突入→ボード→ターン→リバーへ。ノードのアクションをクリックで
// その分岐へ進む（選択中＝ハイライト）。ノード見出しクリックでそのノードのレンジを表示。
const STREET_LABEL = ["FLOP", "TURN", "RIVER"];

type PfStep = { pos: string; stack: number; actions: string[]; taken: number };
type PostStep =
  | { kind: "decision"; pos: string; stack: number; actions: string[]; taken: number }
  | { kind: "board"; label: string; card: string };
type ViewSel = { phase: "pf" | "post"; idx: number };

export default function App() {
  const [pfSteps, setPfSteps] = useState<PfStep[]>([]);
  const [pfCache, setPfCache] = useState<Record<string, PfNodeResponse>>({});
  const [board, setBoard] = useState<string[] | null>(null);
  const [postSteps, setPostSteps] = useState<PostStep[]>([]);
  const [postCache, setPostCache] = useState<Record<string, NodeResponse>>({});
  const [spots, setSpots] = useState<SpotInfo[]>([]);
  const [view, setView] = useState<ViewSel>({ phase: "pf", idx: 0 });
  const [selCell, setSelCell] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [progress, setProgress] = useState<FlopProgress | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    fetchSpots().then(setSpots).catch(() => {});
  }, []);

  // ライン文字列。
  const pfLine = pfSteps.map((s) => String(s.taken));
  const pfKey = pfLine.join(",");
  const pfNode = pfCache[pfKey];
  const inPostflop = pfNode?.kind === "flop";
  const spotId = pfNode?.kind === "flop" ? pfNode.spotId : null;
  const spot = spotId != null ? spots.find((s) => s.id === spotId) : undefined;
  const boardKey = board?.join(",") ?? "";
  const postTokens = postSteps.map((s) => (s.kind === "decision" ? `a${s.taken}` : s.card));
  const postKey = `${spotId}:${boardKey}:${postTokens.join(",")}`;
  const postNode = inPostflop && board ? postCache[postKey] : undefined;

  // 現在（最深）ノードを取得。
  useEffect(() => {
    if (pfNode) return;
    setError(null);
    fetchPf6Node(pfKey).then((r) => setPfCache((c) => ({ ...c, [pfKey]: r }))).catch((e: unknown) => setError(String(e)));
  }, [pfKey, pfNode]);

  useEffect(() => {
    if (!inPostflop || !board || spotId == null || postNode || loading) return;
    setLoading(true);
    setError(null);
    fetchNode(boardKey, spotId, postTokens.join(","))
      .then((r) => setPostCache((c) => ({ ...c, [postKey]: r })))
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setLoading(false));
  }, [inPostflop, board, boardKey, spotId, postKey, postNode, loading]);

  useEffect(() => {
    if (!loading || !boardKey) {
      setProgress(null);
      return;
    }
    let alive = true;
    const id = setInterval(() => {
      fetchFlopProgress(boardKey).then((p) => alive && setProgress(p)).catch(() => {});
    }, 200);
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, [loading, boardKey]);

  // 閲覧中ノード（グリッド表示用）。過去ノードはプレフィックスを取得。
  const viewPfKey = view.phase === "pf" ? pfLine.slice(0, view.idx).join(",") : null;
  const viewPostTokens = view.phase === "post" ? postTokens.slice(0, view.idx).join(",") : null;
  useEffect(() => {
    if (viewPfKey == null || pfCache[viewPfKey]) return;
    fetchPf6Node(viewPfKey).then((r) => setPfCache((c) => ({ ...c, [viewPfKey]: r }))).catch(() => {});
  }, [viewPfKey, pfCache]);
  useEffect(() => {
    if (viewPostTokens == null || spotId == null || !board) return;
    const k = `${spotId}:${boardKey}:${viewPostTokens}`;
    if (postCache[k]) return;
    fetchNode(boardKey, spotId, viewPostTokens).then((r) => setPostCache((c) => ({ ...c, [k]: r }))).catch(() => {});
  }, [viewPostTokens, spotId, board, boardKey, postCache]);

  const viewedPf = view.phase === "pf" ? pfCache[viewPfKey ?? ""] : undefined;
  const viewedPost = view.phase === "post" ? postCache[`${spotId}:${boardKey}:${viewPostTokens}`] : undefined;

  const gridView: NodeView | null = useMemo(() => {
    if (view.phase === "pf") return viewedPf?.kind === "decision" ? nodeView6(viewedPf) : null;
    return viewedPost?.kind === "decision" ? nodeView(viewedPost) : null;
  }, [view.phase, viewedPf, viewedPost]);

  const gridPos =
    view.phase === "pf"
      ? viewedPf?.seat ?? "?"
      : viewedPost?.toAct === 1
        ? spot?.ip ?? "IP"
        : spot?.oop ?? "OOP";
  const gridBoard = view.phase === "post" ? viewedPost?.board ?? board ?? [] : [];
  // 現在の postflop ノードの手番ポジション（閲覧中ノードとは独立）。
  const postCurPos = postNode ? (postNode.toAct === 1 ? spot?.ip ?? "IP" : spot?.oop ?? "OOP") : "?";

  // ---- ハンドラ ----
  const resetPostflop = () => {
    setBoard(null);
    setPostSteps([]);
    setSelCell(null);
  };
  // プリフロ box i でアクション k（i==pfSteps.length は現在ノード）。
  const pfPick = (i: number, k: number) => {
    const info =
      i < pfSteps.length
        ? pfSteps[i]
        : pfNode && pfNode.kind === "decision"
          ? { pos: pfNode.seat as string, stack: pfNode.stack, actions: pfNode.actions }
          : null;
    if (!info) return;
    setPfSteps([...pfSteps.slice(0, i), { ...info, taken: k }]);
    resetPostflop();
    setView({ phase: "pf", idx: i + 1 });
    setSelCell(null);
  };
  const pickBoard = (b: string[]) => {
    setBoard(b);
    setPostSteps([]);
    setView({ phase: "post", idx: 0 });
    setSelCell(null);
  };
  const postPick = (i: number, k: number) => {
    const info =
      i < postSteps.length && postSteps[i].kind === "decision"
        ? (postSteps[i] as Extract<PostStep, { kind: "decision" }>)
        : postNode && postNode.kind === "decision"
          ? { pos: postCurPos, stack: postNode.stack, actions: postNode.actions }
          : null;
    if (!info) return;
    setPostSteps([...postSteps.slice(0, i), { kind: "decision", pos: info.pos, stack: info.stack, actions: info.actions, taken: k }]);
    setView({ phase: "post", idx: i + 1 });
    setSelCell(null);
  };
  const postCard = (card: string) => {
    const street = postNode ? STREET_LABEL[postNode.street + 1] ?? "?" : "?";
    setPostSteps([...postSteps, { kind: "board", label: street, card }]);
    setView({ phase: "post", idx: postSteps.length + 1 });
    setSelCell(null);
  };

  // ---- ストリップ（ノードボックス）の構築 ----
  const boxes: ReactElement[] = [];
  const isSel = (phase: "pf" | "post", idx: number) => view.phase === phase && view.idx === idx;
  // プリフロ（確定済み）。
  pfSteps.forEach((s, i) => {
    boxes.push(
      <DecisionBox key={`pf${i}`} pos={s.pos} stack={s.stack} actions={s.actions} taken={s.taken}
        selected={isSel("pf", i)} onView={() => setView({ phase: "pf", idx: i })} onPick={(k) => pfPick(i, k)} />,
    );
  });
  // プリフロ（現在）。
  if (!inPostflop && pfNode?.kind === "decision") {
    const i = pfSteps.length;
    boxes.push(
      <DecisionBox key="pfcur" pos={pfNode.seat ?? "?"} stack={pfNode.stack} actions={pfNode.actions} taken={null}
        selected={isSel("pf", i)} onView={() => setView({ phase: "pf", idx: i })} onPick={(k) => pfPick(i, k)} />,
    );
  }
  if (!inPostflop && pfNode?.kind === "end") {
    boxes.push(<div key="pfend" className="node disabled"><div className="top"><b>終了</b></div><div className="act">{pfNode.note}</div></div>);
  }
  // フロップ突入後。
  if (inPostflop) {
    boxes.push(
      <div key="flop" className="node" onClick={() => { setBoard(null); setPostSteps([]); }} title="ボード選び直し">
        <div className="top"><b>FLOP</b><span>{spot ? spot.pot.toFixed(1) : ""}</span></div>
        {board ? <div className="board">{board.map((c) => <PCard key={c} code={c} />)}</div> : <div className="act">ボード選択 →</div>}
      </div>,
    );
    postSteps.forEach((s, i) => {
      if (s.kind === "decision") {
        boxes.push(
          <DecisionBox key={`po${i}`} pos={s.pos} stack={s.stack} actions={s.actions} taken={s.taken}
            selected={isSel("post", i)} onView={() => setView({ phase: "post", idx: i })} onPick={(k) => postPick(i, k)} />,
        );
      } else {
        boxes.push(
          <div key={`po${i}`} className="node"><div className="top"><b>{s.label}</b></div>
            <div className="board"><PCard code={s.card} /></div></div>,
        );
      }
    });
    if (board && postNode?.kind === "decision") {
      const i = postSteps.length;
      boxes.push(
        <DecisionBox key="pocur" pos={postCurPos} stack={postNode.stack} actions={postNode.actions} taken={null}
          selected={isSel("post", i)} onView={() => setView({ phase: "post", idx: i })} onPick={(k) => postPick(i, k)} />,
      );
    }
    if (board && postNode?.kind === "chance") {
      boxes.push(
        <div key="pochance" className="node sel"><div className="top"><b>{STREET_LABEL[postNode.street] === "FLOP" ? "TURN" : "RIVER"}</b></div>
          <div className="act">カード選択 →</div></div>,
      );
    }
  }

  return (
    <div className="app">
      <div className="crumb">
        <div className="meta">
          <div className="l">キャッシュ 100bb</div>
          <div className="s">6Max</div>
        </div>
        {boxes}
      </div>

      <div className="body">
        <div className="left">
          {error ? (
            <div className="loading" style={{ color: "#e0524b" }}>
              サーバ接続エラー（cargo run --release --bin server を起動）— {error}
            </div>
          ) : inPostflop && !board ? (
            <CardPicker onPick={pickBoard} />
          ) : view.phase === "post" && loading ? (
            <SolveProgress board={board ?? []} progress={progress} />
          ) : view.phase === "post" && !viewedPost ? (
            <div className="loading">読み込み中…</div>
          ) : view.phase === "post" && viewedPost?.kind === "chance" ? (
            <StreetCards street={viewedPost.street} cards={viewedPost.dealCards} onPick={postCard} />
          ) : view.phase === "post" && (viewedPost?.kind === "showdown" || viewedPost?.kind === "fold") ? (
            <EndMsg text={viewedPost.kind === "fold" ? "このラインはフォールドで終了です。" : "このラインはショーダウンへ（ベットなし）。"} />
          ) : view.phase === "pf" && !viewedPf ? (
            <div className="loading">読み込み中…</div>
          ) : view.phase === "pf" && viewedPf?.kind === "end" ? (
            <EndMsg text={`ハンド終了：${viewedPf.note}`} />
          ) : view.phase === "pf" && viewedPf?.kind === "flop" ? (
            <CardPicker onPick={pickBoard} />
          ) : gridView ? (
            <RangeGrid view={gridView} selCell={selCell} onSelectCell={(l) => setSelCell((c) => (c === l ? null : l))} />
          ) : (
            <div className="loading">読み込み中…</div>
          )}
        </div>
        {gridView && <RightPanel view={gridView} pos={gridPos} board={gridBoard} selLabel={selCell} />}
      </div>
    </div>
  );
}

/** GTO Wizard 風ノードボックス（見出し＝ポジション+スタック、アクション一覧、選択中＝緑枠）。 */
function DecisionBox({
  pos,
  stack,
  actions,
  taken,
  selected,
  onView,
  onPick,
}: {
  pos: string;
  stack: number;
  actions: string[];
  taken: number | null;
  selected: boolean;
  onView: () => void;
  onPick: (k: number) => void;
}) {
  return (
    <div className={`node ${selected ? "sel" : ""}`}>
      <div className="top" onClick={onView} style={{ cursor: "pointer" }}>
        <b>{pos}</b>
        <span>{stack.toFixed(stack % 1 === 0 ? 0 : 1)}</span>
      </div>
      {actions.map((a, k) => (
        <div
          key={a}
          className={`act ${taken === k ? "taken" : ""}`}
          onClick={() => onPick(k)}
          style={{ color: taken === k ? undefined : `rgb(${actionRgb(a)})` }}
        >
          {a}
        </div>
      ))}
    </div>
  );
}

/** 終端ノード（ハンド終了/ショーダウン/フォールド）の表示。 */
function EndMsg({ text }: { text: string }) {
  return (
    <div style={{ paddingTop: 24, maxWidth: 480 }}>
      <div style={{ color: "#cfd3d9", fontWeight: 600, fontSize: 15, marginBottom: 6 }}>{text}</div>
      <div style={{ color: "#8a909a", fontSize: 12 }}>
        上のブレッドクラムでアクションをクリックすると別のラインへ進めます。
      </div>
    </div>
  );
}

function actionRgb(label: string): string {
  if (label.startsWith("Check") || label.startsWith("Call")) return "92,184,120";
  if (label.startsWith("All") || label.startsWith("Jam")) return "200,80,80";
  if (label.startsWith("Fold")) return "110,140,200";
  return "224,120,120"; // Raise / Bet / 3bet / 4bet
}

/** チャンスノードで次のカード（ターン/リバー）を選ぶ。 */
function StreetCards({ street, cards, onPick }: { street: number; cards: string[]; onPick: (card: string) => void }) {
  const set = new Set(cards);
  const suits = ["s", "h", "d", "c"];
  return (
    <div style={{ maxWidth: 600 }}>
      <div style={{ color: "#cfd3d9", fontWeight: 600, marginBottom: 8 }}>
        {STREET_LABEL[street] === "FLOP" ? "ターン" : "リバー"}のカードを選択
      </div>
      <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
        {suits.map((suit) => (
          <div key={suit} style={{ display: "flex", gap: 4 }}>
            {RANKS.map((rank) => {
              const code = rank + suit;
              const ok = set.has(code);
              const { sym, klass } = cardParts(code);
              return (
                <button
                  key={code}
                  disabled={!ok}
                  onClick={() => onPick(code)}
                  className={klass}
                  style={{
                    flex: "1 1 0",
                    minWidth: 0,
                    height: 38,
                    borderRadius: 4,
                    background: "#16181c",
                    border: "1px solid #23262b",
                    cursor: ok ? "pointer" : "not-allowed",
                    opacity: ok ? 1 : 0.18,
                    fontWeight: 700,
                    fontSize: 14,
                    padding: 0,
                  }}
                >
                  {rank}
                  <span style={{ fontSize: 11 }}>{sym}</span>
                </button>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}

/** フロップ解の進捗バー。 */
function SolveProgress({ board, progress }: { board: string[]; progress: FlopProgress | null }) {
  const pct = progress && progress.total > 0 ? Math.round((progress.current / progress.total) * 100) : 0;
  return (
    <div style={{ maxWidth: 480, paddingTop: 8 }}>
      <div style={{ color: "#cfd3d9", fontWeight: 600, marginBottom: 4 }}>フロップを解いています… {board.join(" ")}</div>
      <div style={{ color: "#8a909a", fontSize: 12, marginBottom: 10 }}>
        {progress && progress.total > 0 ? `${progress.current} / ${progress.total} 反復（${pct}%）` : "開始中…"}
      </div>
      <div style={{ height: 10, background: "#16181c", borderRadius: 5, overflow: "hidden", border: "1px solid #23262b" }}>
        <div style={{ height: "100%", width: `${pct}%`, background: "linear-gradient(90deg,#3ddc84,#2bb673)", transition: "width .3s ease" }} />
      </div>
    </div>
  );
}
