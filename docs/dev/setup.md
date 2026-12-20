# 環境構築とビルド

## 前提環境

- Windows 10 以降 (x86_64)。他 OS ではコンパイルしません (`compile_error!`)
- [Rust](https://rustup.rs/) 1.100 (`rust-toolchain.toml`。`rustfmt`・`clippy`・`rust-analyzer` を含む)
- Visual Studio の C++ ビルドツール (MSVC)
- [CMake](https://cmake.org/) (CTranslate2 のコンパイル)
- [Node.js](https://nodejs.org/) (26 以降。画面のビルドと Markdown などの検査。`.node-version` は 26 で、`.npmrc` の `engine-strict=true` により古い Node では `pnpm install` が失敗します。導入例: `winget install OpenJS.NodeJS`。[画面](#画面))
- [pnpm](https://pnpm.io/) 11 (直下の `package.json` の `packageManager` で版を固定。リポジトリ直下がワークスペースのルートで、画面 `crates/lokutrans/ui/` をメンバーに持ちます。ロックファイルは直下の `pnpm-lock.yaml` の 1 つです。導入例: `corepack enable pnpm` または `winget install pnpm.pnpm`)
- WebView2 ランタイム (画面の表示。OS 標準のものを使います。Windows 11 と更新済みの Windows 10 には入っています)
- PowerShell 7 以降 (リポジトリの `scripts/windows/*.ps1` を使う場合)

品質チェックと配布物の作成では、次も必要です。

| 用途 | ツール | 導入例 |
| --- | --- | --- |
| サプライチェーン監査 | [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) | `cargo install cargo-deny --locked` |
| MSI 作成 | [cargo-wix](https://github.com/volks73/cargo-wix) と WiX Toolset v3 | `cargo install cargo-wix --locked` と `winget install WiXToolset.WiXToolset` |
| MSI / ポータブル ZIP の同梱文書 | [cargo-about](https://github.com/EmbarkStudios/cargo-about) と [mdBook](https://rust-lang.github.io/mdBook/) (固定版) | `cargo install cargo-about --locked --features cli` と `cargo install mdbook --locked --version <固定版>` ([同梱文書](scripts.md#同梱文書)) |
| アイコンの再生成 (`scripts/make-icon.py`) | [uv](https://docs.astral.sh/uv/) | `winget install astral-sh.uv` ([Python スクリプトの依存](scripts.md#python-スクリプトの依存)) |

推奨エディタ拡張は [`.vscode/extensions.json`](../../.vscode/extensions.json) にあります。保存時フォーマット・ESLint の自動修正・Clippy (`-D warnings`) は [`.vscode/settings.json`](../../.vscode/settings.json) で有効です。品質チェック・Clippy・テスト・画面のビルドは [`.vscode/tasks.json`](../../.vscode/tasks.json) のタスク (`Tasks: Run Task`) から実行できます。

## ビルド

先に `crates/lokutrans/ui/` で画面をビルドしてください ([画面](#画面))。`ui/dist` が無いと build.rs が止まります。

```powershell
cd crates/lokutrans/ui; pnpm install --frozen-lockfile; pnpm run build; cd ../../..
cargo build
cargo build --release
```

CPU のみで推論します。CUDA は使いません。行列演算は oneDNN、並列化は MSVC の OpenMP (`vcomp140.dll`) で、x64 専用です。`vcomp140.dll` は Visual Studio と一緒に入るため、開発機ではそのまま動きます。配布物には実行ファイルの隣に同梱します ([スクリプトと同梱文書](scripts.md#openmp-ランタイム-vcomp140dll))。

PDF の翻訳には `pdfium.dll` が実行ファイルと同じフォルダに必要です。開発時は一度だけ次を実行して、`target/debug` と `target/release` に置いてください (配布物には `build-msi.ps1` / `build-portable.ps1` が同梱します。詳細は [スクリプトと同梱文書](scripts.md#pdfium-pdfiumdll))。

```powershell
./scripts/windows/fetch-pdfium.ps1
```

翻訳モデル Hy-MT3 には、実行ファイルの隣の `llama\` に llama.cpp の `llama-server.exe` と DLL が必要です。開発時は一度だけ次を実行して、`target/debug/llama` と `target/release/llama` に置いてください (詳細は [スクリプトと同梱文書](scripts.md#llamacpp-llama))。

```powershell
./scripts/windows/fetch-llama.ps1
```

初回は CTranslate2・oneDNN・SentencePiece・TLS 用の C/C++ をソースから組むため時間がかかります。2 回目以降は増分ビルドです。`cargo clean` を頻繁に使うと毎回初回相当になります。

スクリプトから実行する場合:

```powershell
./scripts/windows/build.ps1
./scripts/windows/build.ps1 --release
```

Windows では CTranslate2 に合わせて静的 CRT (`crt-static`) でリンクし、リンクには `rust-lld` を使います ([`.cargo/config.toml`](../../.cargo/config.toml))。リンクで問題が出る場合は `linker` 行を外してください。

### 画面

UI の画面 ([アーキテクチャ](architecture.md#ui)) は `crates/lokutrans/ui/` の Vite + TypeScript です。画面 (`ui/dist`) は build.rs が exe へ埋め込むため、`cargo build` / `cargo test` / `cargo clippy` の前に `crates/lokutrans/ui/` でビルドしてください (無いと build.rs が止まります。`scripts/windows/` のスクリプトは先にビルドします)。画面だけを直したときも、`pnpm run build` のあとに `cargo build` し直します (`ui/dist` の変更で build.rs が再実行されます)。`ui/` のソースが `ui/dist` より新しいまま cargo を実行すると、build.rs が「古い画面が埋め込まれる」という警告 (`cargo:warning`) を出します。手で実行した cargo やブランチの切り替えのあとでも気付けます。

```powershell
cd crates/lokutrans/ui
pnpm install --frozen-lockfile
pnpm run build
cd ..
cargo run
```

画面のコードを直したら、`crates/lokutrans/ui/` で `pnpm run format` (Prettier) と `pnpm run lint` (ESLint) と `pnpm run lint:css` (Stylelint) と `pnpm run test` (`node --test`) も通してください (`check.ps1` も実行します)。`pnpm install` は `crates/lokutrans/ui/` で実行してもワークスペース全体 (直下の検査用の依存を含む) を入れます。

リポジトリ全体の検査は直下で実行します。Markdown の書式は `pnpm run lint:md` (直すときは `pnpm run lint:md:fix`。設定は `.markdownlint-cli2.jsonc`)、未使用の export・ファイル・依存は `pnpm run knip` (設定は `knip.json`)、npm 依存の脆弱性は `pnpm run audit:deps` (high 以上で失敗) です。

### プロファイル

| プロファイル | 用途 | 備考 |
| --- | --- | --- |
| `dev` | 日常の開発 | 増分ビルド、自前クレートはフルデバッグ |
| `release` | 手元の最適化実行 | thin LTO、strip |
| `dist` | MSI / ポータブルなど配布 | fat LTO、`codegen-units = 1`。`scripts/windows/build-msi.ps1` と `scripts/windows/build-portable.ps1` が使用 |

CTranslate2 本体は CMake 側で最適化済みなので、`dist` と `release` の差は主に Rust 部分です。

### 開発ビルドと製品版

debug ビルド (`dev` プロファイル。`cargo build` / `cargo run`) は、インストール済みの製品版と同時に動かしてもデータを壊し合わないよう、次を製品版と分けています。`release` と `dist` は製品版と同じ扱いです。

| 項目 | debug ビルド | `release` / `dist` |
| :--- | :--- | :--- |
| データフォルダ | `%APPDATA%\lokutrans-dev` (設定・用語集・履歴) と `%LOCALAPPDATA%\lokutrans-dev` (ログ・モデル・途中経過) | `%APPDATA%\lokutrans` と `%LOCALAPPDATA%\lokutrans` (製品版と共有) |
| 単一インスタンス | 製品版と別。同時に起動できる | 製品版と共通。製品版が起動中なら、その翻訳ウィンドウを開いて終了する |
| ログイン時起動の登録名 | `Lokutrans (dev)` | `Lokutrans` |
| コンソールウィンドウ | 開く (コンソール アプリとしてビルドする) | 開かない |
| `pdfium.dll` の場所 | 環境変数 `LOKUTRANS_PDFIUM` で上書きできる | 実行ファイルと同じフォルダのみ |
| `llama-server.exe` の場所 | 環境変数 `LOKUTRANS_LLAMA` で上書きできる | 実行ファイルの隣の `llama\` のみ |

- モデルも製品版と共有しないため、debug ビルドでは初めて訳すときに取り直します。手元で変換したモデルを使うときは [モデル (開発時)](models.md) を参照してください
- `cargo build --release` の実行ファイルは製品版の設定・履歴をそのまま読み書きします。製品版のデータに触れずに最適化ビルドを試すときは、実行ファイルの隣に空の `portable` ファイルを置いてポータブルとして起動してください。ビルドの種類に依らず `{exe}\data` を使います (初回は製品版の設定・用語集・履歴・モデルを `data\` へ複製して始めます。製品版側は書き換えません)

### パスが長すぎるとき

CTranslate2 のコンパイルでパスが長すぎると失敗することがあります。短い `CARGO_TARGET_DIR` を指定してください。

```powershell
$env:CARGO_TARGET_DIR = "C:\b\lt"
cargo build --release
```
