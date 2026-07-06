import { PCard } from "./cards";

export interface CrumbNode {
  id: string;
  kind: "pf" | "board" | "post";
  pos?: string;
  stack?: string;
  taken?: string;
  acts?: string[];
  label?: string;
  pot?: string;
  cards?: string[];
  disabled?: boolean;
  /** クリック時に選択するノード（盤ノードは直後の意思決定へ） */
  goto: string;
}

interface Props {
  nodes: CrumbNode[];
  sel: string;
  onSelect: (id: string) => void;
}

export default function Breadcrumb({ nodes, sel, onSelect }: Props) {
  return (
    <div className="crumb">
      <div className="meta">
        <div className="l">キャッシュ 100bb</div>
        <div className="s">6Max NL25</div>
        <div className="s" style={{ color: "#8a909a" }}>
          HU heads-up
        </div>
      </div>
      {nodes.map((n) => {
        const active = sel === n.id || sel === n.goto;
        const cls = `node ${active ? "sel" : ""} ${n.disabled ? "disabled" : ""}`;
        const click = () => {
          if (!n.disabled) onSelect(n.goto);
        };
        if (n.kind === "board") {
          const cards = n.cards ?? [];
          return (
            <div key={n.id} className={cls} onClick={click}>
              <div className="top">
                <b>{n.label}</b>
                <span>{n.pot}</span>
              </div>
              {cards.length > 0 ? (
                <div className="board">
                  {cards.map((c) => (
                    <PCard key={c} code={c} />
                  ))}
                </div>
              ) : (
                <div className="act">ボード選択 →</div>
              )}
            </div>
          );
        }
        return (
          <div key={n.id} className={cls} onClick={click}>
            <div className="top">
              <b>{n.pos}</b>
              <span>{n.stack}</span>
            </div>
            {(n.acts ?? []).map((a) => (
              <div key={a} className={`act ${a === n.taken ? "taken" : ""}`}>
                {a}
              </div>
            ))}
          </div>
        );
      })}
    </div>
  );
}
