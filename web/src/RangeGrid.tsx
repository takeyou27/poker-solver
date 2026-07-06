import { RANKS, cellLabel } from "./deck";
import type { NodeView } from "./view";

interface Props {
  view: NodeView;
  selCell: string | null;
  onSelectCell: (label: string) => void;
}

export default function RangeGrid({ view, selCell, onSelectCell }: Props) {
  const cells = [];
  for (let i = 0; i < 13; i++) {
    for (let j = 0; j < 13; j++) {
      const label = cellLabel(i, j);
      const g = view.grid.get(label);
      const w = g?.weight ?? 0;
      if (w <= 0.004) {
        cells.push(
          <div key={label} className="cell dim">
            <span className="lab">{label}</span>
          </div>,
        );
        continue;
      }
      const strat = g!.strat;
      cells.push(
        <button
          key={label}
          className={`cell ${selCell === label ? "sel2" : ""}`}
          onClick={() => onSelectCell(label)}
          title={label}
        >
          <div className="wfill" style={{ height: `${w * 100}%` }}>
            {view.actions.map((a, k) =>
              (strat[k] ?? 0) > 0.004 ? (
                <div key={a.key} style={{ width: `${strat[k] * 100}%`, background: `rgb(${a.rgb})` }} />
              ) : null,
            )}
          </div>
          <span className="lab">{label}</span>
        </button>,
      );
    }
  }
  return (
    <div className="grid" style={{ userSelect: "none" }}>
      {cells}
    </div>
  );
}
