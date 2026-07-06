# poker-solver

ローカル・オフラインの GTO ポーカー学習ツール（6max / HU・100bb NLHE キャッシュ）。
Rust 製ソルバー＋API サーバと、React（Vite）製の Web UI で構成。プリフロップの
アクション連鎖をブレッドクラムで辿り、フロップ→ターン→リバーをシームレスに参照できる
（GTO Wizard 風）。

- **プリフロップ**: 6max を自前 CFR で解く（RFI / call / 3bet / 4bet、コールドコール対応・HU限定抽象化）。
- **ポストフロップ**: フロップを強度バケッティング（mean-field 近似）で高速に解く（~3秒/フロップ）。
  1回のフロップ解にターン/リバーも内包し、ツリー走査で全ストリートを即参照。
- 外部サービス通信なし。`127.0.0.1:7878` で待受し、ブラウザで開く。

## 必要なもの
- Rust（`rustup`、`rust-toolchain.toml` のバージョン）
- Node.js / npm（Web ビルド用）

## 開発（ホットリロード）
2 ターミナルで:
```bash
# 端末1: API サーバ（起動時にプリフロを解く ~40秒）
cargo run --release --bin server

# 端末2: Vite 開発サーバ（/api を :7878 にプロキシ）
cd web && npm install && npm run dev
# 表示された http://localhost:5173 を開く
```

## ローカルで本番同様に動かす
```bash
cd web && npm run build && cd ..     # web/dist を生成
cargo run --release --bin server     # web/dist を静的配信
# http://127.0.0.1:7878 を開く
```

## 配布（フォルダ配布）
`server` は外部依存ゼロの自己完結バイナリ、Web は事前ビルドした静的ファイル。
配布物は「バイナリ＋`web/dist`＋起動スクリプト」を固めたフォルダ。起動スクリプトが
そのフォルダに `cd` してから起動するので、`web/dist` の相対パス配信も問題なく動く。

**重要：クロスコンパイルはせず、配布先と同じ OS/CPU の実機でビルドする。**
`.cargo/config.toml` の `target-cpu=native` はビルドマシン CPU 専用の最適化で、
**そのまま配ると他マシンでクラッシュする**。配布ビルドは下記のように `RUSTFLAGS` で
ポータブルな `target-cpu` に上書きすること。

### macOS（Apple Silicon）
```bash
bash scripts/package.sh          # → poker-solver-dist.zip
```
受け取った人：解凍 → `run.command` をダブルクリック。初回は Gatekeeper 警告 →
右クリック→開く、または `xattr -d com.apple.quarantine poker-solver run.command`。

### macOS（Intel）
Apple Silicon Mac からでもクロスビルド可（Apple のツールチェーンが同梱）:
```bash
rustup target add x86_64-apple-darwin
RUSTFLAGS="-C target-cpu=x86-64-v2" cargo build --release --bin server --target x86_64-apple-darwin
```
`target/x86_64-apple-darwin/release/server` を `poker-solver` として、`web/dist`・
`run.command`（macOS版 `scripts/package.sh` の中身を流用）と同じフォルダに入れて zip。
両アーキ 1 本にするなら `lipo -create` で universal binary 化も可。

### Linux
Linux 実機で（musl 静的リンク＝glibc 非依存で全 Linux 互換）:
```bash
rustup target add x86_64-unknown-linux-musl   # 初回のみ（必要なら musl-tools も）
bash scripts/package-linux.sh                 # → poker-solver-linux.tar.gz
```
受け取った人：解凍 → `./run.sh`（または `./poker-solver`）。`xdg-open` で自動的に
ブラウザを開こうとする。

### Windows
Windows 実機で（MSVC ツールチェーン推奨）:
```powershell
cd web; npm install; npm run build; cd ..
$env:RUSTFLAGS="-C target-cpu=x86-64-v2"
cargo build --release --bin server
```
配布フォルダを作り、次を同じ階層に置いて zip:
- `target\release\server.exe` を `poker-solver.exe` にリネーム
- `web\dist\`（フォルダごと）
- 下記 `run.bat`
```bat
@echo off
cd /d "%~dp0"
echo 6max GTO solver を起動します（プリフロ計算に ~40秒）。ブラウザは自動で開きます。
start "" /b cmd /c "timeout /t 50 >nul & start "" http://127.0.0.1:7878"
poker-solver.exe
pause
```
受け取った人：解凍 → `run.bat` をダブルクリック（SmartScreen 警告が出たら
「詳細情報」→「実行」）。自動で開かない場合は http://127.0.0.1:7878 を手動で開く。

### 共通の注意
- **`target-cpu`**: 上記のように配布は `x86-64-v2`（Intel/AMD の広い互換）/ `apple-m1`
  （全 Apple Silicon）を使う。その実機専用でよければ `native` が最速。
- **起動時間**: 毎起動でプリフロ計算に ~40 秒。フロップは初回参照時に ~3 秒。
- **ポート**: `127.0.0.1:7878` 固定（`server.rs` の `ADDR`）。

## 事前計算（任意・フロップを即応答にしたい場合）
フロップをオンデマンドで解く代わりに、全カノニカル 1755 フロップを事前計算して
即ロードできる（`flop_<scenario>.bin`）。全 3 局面で ~数時間（バケッティング）:
```bash
cargo run --release --bin precompute -- all      # 再開可能・局面別ファイル
```
`server` は起動時に `flop_*.bin` があれば自動ロードする。配布に含める場合は zip に同梱。

## 構成
- `crates/solver-core` — ドメイン型とソルバー（`preflop6` / `flop` / `turn` / `river` / `iso` / `bucket` …）
- `crates/solver-cli` — `server`（API＋静的配信）/ `precompute` / `bucket_check`
- `web` — Vite + React の UI（ノードストリップ・レンジグリッド・右パネル）
