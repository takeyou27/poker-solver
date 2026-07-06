#!/usr/bin/env bash
# 配布用フォルダ（server バイナリ＋web/dist＋起動スクリプト）を組み立てて zip 化する。
# Apple Silicon (M1以降) 向けのポータブルビルド。実行: bash scripts/package.sh
set -euo pipefail
cd "$(dirname "$0")/.."

DIST="poker-solver-dist"

echo "[1/4] web ビルド..."
(cd web && npm run build)

echo "[2/4] server ビルド（ポータブル: target-cpu=apple-m1）..."
# 配布バイナリは target-cpu=native 不可（他マシンでクラッシュ）。M1 ベースラインなら
# 全 Apple Silicon で動く。RUSTFLAGS は .cargo/config.toml の設定を上書きする。
RUSTFLAGS="-C target-cpu=apple-m1" cargo build --release --bin server

echo "[3/4] $DIST/ を組み立て..."
rm -rf "$DIST"
mkdir -p "$DIST/web"
cp target/release/server "$DIST/poker-solver"
cp -R web/dist "$DIST/web/dist"

cat > "$DIST/run.command" <<'EOF'
#!/usr/bin/env bash
# ダブルクリックで起動。サーバ待受後にブラウザを自動で開く。
cd "$(dirname "$0")"
echo "6max GTO ソルバーを起動します（プリフロップ計算に ~40秒）..."
(
  for _ in $(seq 1 180); do
    if curl -s http://127.0.0.1:7878/api/preflop/hu >/dev/null 2>&1; then
      open http://127.0.0.1:7878 2>/dev/null || xdg-open http://127.0.0.1:7878 2>/dev/null || true
      break
    fi
    sleep 1
  done
) &
./poker-solver
EOF
chmod +x "$DIST/run.command" "$DIST/poker-solver"

cat > "$DIST/README.txt" <<'EOF'
6max / HU GTO ソルバー（ローカル・オフライン）

使い方:
  1. run.command をダブルクリック
     （初回は「開発元を確認できません」→ 下記 Gatekeeper 参照）
  2. 「listening on http://127.0.0.1:7878」表示後、自動でブラウザが開きます
     開かない場合は手動で http://127.0.0.1:7878 を開いてください
  3. 終了はターミナルウィンドウを閉じる（または Ctrl-C）

初回起動 (macOS Gatekeeper):
  警告が出たら poker-solver と run.command を右クリック →「開く」。
  またはターミナルでこのフォルダに移動して:
    xattr -d com.apple.quarantine poker-solver run.command

注意:
  - 起動のたびにプリフロップ計算で ~40 秒かかります。
  - フロップは初回参照時にその場で解きます（~3 秒）。
  - Apple Silicon (M1 以降) 用ビルドです。Intel Mac では動きません。
EOF

echo "[4/4] zip..."
rm -f "${DIST}.zip"
zip -rq "${DIST}.zip" "$DIST"
echo "完成: ${DIST}.zip （このファイルを配布）"
