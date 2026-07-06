// アクション凡例：頻度の積み上げバー＋各アクションのカード（GTO Wizard 風）。

import { actionTotals, type ActionDef, type HandFreqs } from "./util";

interface ActionLegendProps {
  handFreqs: HandFreqs;
  actions: ActionDef[];
}

export default function ActionLegend({ handFreqs, actions }: ActionLegendProps) {
  const totals = actionTotals(handFreqs, actions);
  return (
    <div className="mb-4">
      <div className="flex gap-2">
        {actions.map((a) => {
          const t = totals[a.key];
          return (
            <div
              key={a.key}
              className="flex-1 rounded-md px-3 py-2 text-white"
              style={{ background: `rgb(${a.rgb})` }}
            >
              <div className="text-sm font-medium opacity-90">{a.label}</div>
              <div className="mt-1 flex items-baseline justify-between">
                <span className="text-2xl font-bold tabular-nums">{t.pct.toFixed(1)}%</span>
                <span className="text-xs opacity-80 tabular-nums">
                  {t.combos.toFixed(1)} combos
                </span>
              </div>
            </div>
          );
        })}
      </div>
      {/* 積み上げバー */}
      <div className="mt-1.5 flex h-2 overflow-hidden rounded">
        {actions.map((a) => (
          <div
            key={a.key}
            style={{ width: `${totals[a.key].pct}%`, background: `rgb(${a.rgb})` }}
          />
        ))}
      </div>
    </div>
  );
}
