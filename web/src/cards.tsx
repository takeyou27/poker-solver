import { cardParts } from "./deck";

/** ブレッドクラム/ボード用の大きめカードタイル（"Js" 形式）。 */
export function PCard({ code }: { code: string }) {
  const { rank, sym, klass } = cardParts(code);
  return (
    <div className={`pcard ${klass}`}>
      {rank}
      <small>{sym}</small>
    </div>
  );
}

/** コンボヘッダ用の小さな4色カード表記（"As" 形式）。 */
export function MiniCard({ code }: { code: string }) {
  const { rank, sym, klass } = cardParts(code);
  return (
    <span className={klass}>
      {rank}
      {sym}
    </span>
  );
}
