import { PCard, MiniCard } from "./cards";
import { comboCount, comboKey, suitCombos } from "./deck";
import type { NodeView } from "./view";

interface Props {
  view: NodeView;
  pos: string; // 手番のポジション
  board: string[]; // 公開済みボード
  selLabel: string | null; // 選択中のハンド（なければ sampleH）
}

export default function RightPanel({ view, pos, board, selLabel }: Props) {
  // アクション凡例（到達重み込み combos と割合）。
  const totals = view.actions.map(() => 0);
  let mass = 0;
  for (const [label, g] of view.grid) {
    const cc = comboCount(label) * g.weight;
    mass += cc;
    g.strat.forEach((p, k) => (totals[k] += p * cc));
  }
  const pct = totals.map((t) => (mass > 0 ? (t / mass) * 100 : 0));

  const label = selLabel ?? view.sampleH;
  const combos = suitCombos(label);
  const classStrat = view.grid.get(label)?.strat;
  const cols = label.length === 2 ? 3 : label.endsWith("s") ? 2 : 3;

  return (
    <div className="right">
      {/* 概要 */}
      <div className="chips">
        {[
          ["BB", "97.5"],
          ["SB", "99.5"],
        ].map(([p, st]) => (
          <div key={p} className={`chip ${p === pos ? "on" : ""}`}>
            <div className="p">{p}</div>
            <div className="v">{st}</div>
          </div>
        ))}
        <div className="potline">
          <span>9.1BB</span>
          <div className="board">
            {board.map((c) => (
              <PCard key={c} code={c} />
            ))}
          </div>
        </div>
      </div>

      <div className="legend">
        <div className="legbars">
          {view.actions.map((a, k) => (
            <div key={a.key} className="lb" style={{ background: `rgb(${a.rgb})` }}>
              <div className="n">{a.label}</div>
              <div className="row">
                <span className="pct">{pct[k].toFixed(1)}%</span>
                <span className="cmb">{totals[k].toFixed(1)} combos</span>
              </div>
            </div>
          ))}
        </div>
        <div className="stack">
          {view.actions.map((a, k) => (
            <div key={a.key} style={{ width: `${pct[k]}%`, background: `rgb(${a.rgb})` }} />
          ))}
        </div>
      </div>

      {/* ハンド（スート別コンボ） */}
      <div className="combos" style={{ gridTemplateColumns: `repeat(${cols},1fr)` }}>
        {combos.map(([c1, c2]) => {
          const strat = view.comboStrat ? view.comboStrat.get(comboKey(c1, c2)) : classStrat;
          const blocked = !strat;
          return (
            <div key={c1 + c2} className={`combo ${blocked ? "dark" : ""}`}>
              <div className="ch">
                <MiniCard code={c1} />
                <MiniCard code={c2} />
                <span className="pct">%</span>
              </div>
              {blocked ? (
                <div className="cbody" />
              ) : (
                <>
                  <div className="cbody">
                    {view.actions.map((a, k) =>
                      (strat![k] ?? 0) > 0.004 ? (
                        <div
                          key={a.key}
                          className="seg"
                          style={{ width: `${strat![k] * 100}%`, background: `rgb(${a.rgb})` }}
                        />
                      ) : null,
                    )}
                  </div>
                  <div className="rows">
                    {view.actions.map((a, k) => (
                      <div key={a.key} className="r">
                        <span>{a.label}</span>
                        <span>{((strat![k] ?? 0) * 100).toFixed(1)}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
