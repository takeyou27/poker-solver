#!/usr/bin/env bash
# Linux 配布用フォルダを組み立てて tar.gz 化する。musl 静的リンクで glibc 非依存
# （どの Linux でも動く）。Linux 実機で実行: bash scripts/package-linux.sh
#
# 事前準備（1回だけ）:
#   rustup target add x86_64-unknown-linux-musl
#   # musl リンカが必要な環境なら: sudo apt install musl-tools  など
set -euo pipefail
cd "$(dirname "$0")/.."

DIST="poker-solver-linux"
TARGET="x86_64-unknown-linux-musl"

echo "[1/4] web ビルド..."
(cd web && npm run build)

echo "[2/4] server ビルド（$TARGET・ポータブル x86-64-v2）..."
# 静的リンク＋x86-64-v2（SSE4.2・2010年以降の大半のCPU）で広く動く。
# その実機専用でよければ RUSTFLAGS="-C target-cpu=native" でさらに速い。
RUSTFLAGS="-C target-cpu=x86-64-v2" cargo build --release --bin server --target "$TARGET"

echo "[3/4] $DIST/ を組み立て..."
rm -rf "$DIST"
mkdir -p "$DIST/web"
cp "target/$TARGET/release/server" "$DIST/poker-solver"
cp -R web/dist "$DIST/web/dist"

cat > "$DIST/run.sh" <<'EOF'
#!/usr/bin/env bash
cd "$(dirname "$0")"
echo "6max GTO ソルバーを起動します（プリフロップ計算に ~40秒）..."
(
  for _ in $(seq 1 180); do
    if curl -s http://127.0.0.1:7878/api/preflop/hu >/dev/null 2>&1; then
      xdg-open http://127.0.0.1:7878 >/dev/null 2>&1 || true
      break
    fi
    sleep 1
  done
) &
./poker-solver
EOF
chmod +x "$DIST/run.sh" "$DIST/poker-solver"

cat > "$DIST/README.txt" <<'EOF'
6max / HU GTO ソルバー（ローカル・オフライン / Linux）

使い方:
  1. ターミナルで解凍したフォルダに移動し  ./run.sh
     （または実行権限があれば ./poker-solver を直接）
  2. 「listening on http://127.0.0.1:7878」表示後、ブラウザで開く
     （run.sh は自動で xdg-open を試みます）
  3. 終了は Ctrl-C

注意:
  - 起動のたびにプリフロップ計算で ~40 秒。
  - フロップは初回参照時にその場で解きます（~3 秒）。
  - musl 静的リンク済み（glibc 非依存・x86_64 Linux で広く動作）。
EOF

echo "[4/4] tar.gz..."
rm -f "${DIST}.tar.gz"
tar czf "${DIST}.tar.gz" "$DIST"
echo "完成: ${DIST}.tar.gz （このファイルを配布）"
