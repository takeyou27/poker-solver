import { useState } from "react";
import { PCard } from "./cards";
import { RANKS, cardParts } from "./deck";

const SUITS = ["s", "h", "d", "c"]; // 行の並び（♠♥♦♣）

/** GTO Wizard 風のカードグリッドでフロップ3枚を選ぶ。 */
export default function CardPicker({ onPick }: { onPick: (board: string[]) => void }) {
  const [sel, setSel] = useState<string[]>([]);

  const toggle = (code: string) => {
    setSel((cur) => {
      if (cur.includes(code)) return cur.filter((c) => c !== code);
      if (cur.length >= 3) return cur; // 3枚まで
      return [...cur, code];
    });
  };

  const full = sel.length === 3;

  return (
    <div style={{ maxWidth: 600 }}>
      <div style={{ color: "#cfd3d9", fontWeight: 600, marginBottom: 8 }}>
        フロップのボードを選択（3枚）
      </div>

      {/* 選択中プレビュー＋操作 */}
      <div style={{ display: "flex", alignItems: "center", gap: 10, marginBottom: 12, minHeight: 36 }}>
        <div style={{ display: "flex", gap: 4 }}>
          {[0, 1, 2].map((i) =>
            sel[i] ? (
              <PCard key={i} code={sel[i]} />
            ) : (
              <div
                key={i}
                style={{
                  width: 26,
                  height: 34,
                  borderRadius: 4,
                  border: "1px dashed #2a2e34",
                  background: "#0f1113",
                }}
              />
            ),
          )}
        </div>
        <button
          disabled={!full}
          onClick={() => onPick(sel)}
          style={{
            padding: "7px 14px",
            background: full ? "rgba(61,220,132,.15)" : "#16181c",
            border: `1px solid ${full ? "rgba(61,220,132,.5)" : "#23262b"}`,
            borderRadius: 6,
            color: full ? "#3ddc84" : "#5f656e",
            cursor: full ? "pointer" : "not-allowed",
            fontSize: 14,
          }}
        >
          このフロップを解く
        </button>
        {sel.length > 0 && (
          <button
            onClick={() => setSel([])}
            style={{
              padding: "7px 12px",
              background: "transparent",
              border: "1px solid #23262b",
              borderRadius: 6,
              color: "#9aa0a8",
              cursor: "pointer",
              fontSize: 13,
            }}
          >
            クリア
          </button>
        )}
      </div>

      {/* 4×13 カードグリッド */}
      <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
        {SUITS.map((suit) => (
          <div key={suit} style={{ display: "flex", gap: 4 }}>
            {RANKS.map((rank) => {
              const code = rank + suit;
              const { sym, klass } = cardParts(code);
              const selected = sel.includes(code);
              const disabled = !selected && full;
              return (
                <button
                  key={code}
                  onClick={() => toggle(code)}
                  disabled={disabled}
                  className={klass}
                  style={{
                    flex: "1 1 0",
                    minWidth: 0,
                    height: 38,
                    borderRadius: 4,
                    background: selected ? "#2a3340" : "#16181c",
                    border: selected ? "2px solid #3ddc84" : "1px solid #23262b",
                    cursor: disabled ? "not-allowed" : "pointer",
                    opacity: disabled ? 0.3 : 1,
                    fontWeight: 700,
                    fontSize: 14,
                    fontVariantNumeric: "tabular-nums",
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
