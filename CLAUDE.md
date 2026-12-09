# CLAUDE.md

Lokutrans は FuguMT / quickmt (CTranslate2) を使う完全ローカルの日英翻訳アプリ。Windows 専用のトレイ常駐 GUI で、Rust 1.100 / edition 2024。UI は WebView2 (wry + tao) で、画面は `crates/lokutrans/ui/` の Vite + TypeScript。

ビルド手順・ディレクトリ構成・アーキテクチャ・Git 運用・リリース手順は [docs/dev/](docs/dev/README.md)、利用者向けの説明は [docs/user/](docs/user/introduction.md) (概要は [README.md](README.md)) を参照する。ここには作業時に間違えやすい点だけを置く。

## 構成

ディレクトリ構成・モジュールの責務・アーキテクチャは [docs/dev/architecture.md](docs/dev/architecture.md) が唯一の説明で、ここには複製しない。作業時に間違えやすい点だけを挙げる。

- ワークスペースは `crates/lokutrans/` (本体) と `crates/lokutrans-updater/` (更新プログラム) の 2 クレート。ルートの `Cargo.toml` は版・依存の版・Lint 方針・プロファイルを共有するだけで、各クレートは `workspace = true` で参照する。リポジトリ直下での引数なしの `cargo build` / `test` / `clippy` は両方を対象にする
- 更新プログラムは `%TEMP%` へ単体でコピーして動かすため、本体のクレートや翻訳エンジンに依存させない。署名の公開鍵は同クレートの `build.rs` が埋め込む
- 画面に依存しない処理 (Win32・スレッド・文言) は `webui/` ではなく `desktop/` に置く
- 結合テスト (`crates/lokutrans/tests/flow/`。1 つのバイナリ `flow` にまとめ、`main.rs` の `#[cfg(test)] mod` で読み込む) は実モデルを使わず、ファイル翻訳は `TranslatorService::with_stub_translator` の固定応答で通す。実モデルを使うのは `glossary_model.rs` (`#[ignore]`) だけ
- `assets/`・`wix/`・`keys/`・`docs/`・`scripts/` は両クレートや配布物で共有するため直下に置く。cargo もスクリプトも直下で実行する
- `docs/user/` は mdBook 原稿 (MSI / ポータブル ZIP に同梱)、`docs/dev/` は開発者向け (同梱しない)。`keys/update-signing/` には公開鍵 (`*.pub`) のみ置く

## コマンド

```powershell
cd crates/lokutrans/ui; pnpm install --frozen-lockfile; pnpm run build; cd ../../..  # 画面のビルド。cargo の各コマンドより先に要る
cargo build                         # 初回は CTranslate2 をソースから組むため長い。cargo clean は避ける
cargo test --all-targets            # ユニット + 結合テスト (実モデル不要)
cargo test --test flow <モジュール>::  # 結合テストを絞る (例: robustness::)
cargo clippy --all-targets -- -D warnings
cargo fmt

pnpm run lint:md                    # Markdown の書式 (直下で実行。直すときは lint:md:fix)
pnpm run knip                       # 未使用の export・ファイル・依存 (直下で実行)

# 完了前の品質チェック一式 (fmt 検証 / clippy / cargo deny / test / doctest / doc / 画面 / Markdown / knip / pnpm audit)
./scripts/windows/check.ps1
# 作業中は origin/develop からの変更に関係するレーンだけに絞れる (PR 前・リリース前は -Quick なしで通す)
./scripts/windows/check.ps1 -Quick
```

- 変更後は最低限 `cargo fmt` と `cargo clippy --all-targets -- -D warnings` と `cargo test --all-targets` を通す。仕上げはスキル `/check` (`check.ps1`)
- Windows 以外ではコンパイルしない (`compile_error!`)
- 本体の build.rs が `ui/dist` を埋め込むので、無ければ先に `crates/lokutrans/ui/` で `pnpm install --frozen-lockfile` と `pnpm run build` を実行する。画面だけを直したときも `pnpm run build` してから cargo を実行する (応答の終わりには Stop フック `.claude/hooks/rebuild-ui.ps1` も作り直し、失敗すればエラーを返す)。画面に依存しない処理 (Win32・スレッド・文言) は `webui/` ではなく `desktop/` に置く
- Tauri は使わない (MPL-2.0 の依存を持ち `deny.toml` の方針に合わない)。npm 依存も同じ方針で、`crates/lokutrans/ui/scripts/check-licenses.mjs` で確かめる (ワークスペース全体が対象)
- npm はリポジトリ直下が pnpm ワークスペースのルートで、画面 `crates/lokutrans/ui/` がメンバー。ロックファイル・`packageManager`・`.npmrc`・`.node-version` は直下にだけ置く。直下の `package.json` には検査用の依存 (markdownlint-cli2・knip) だけを置き、画面の依存は `crates/lokutrans/ui/package.json` に足す
- PDF 翻訳を実アプリで動かすには `pdfium.dll` が exe の隣に要る。開発時は `./scripts/windows/fetch-pdfium.ps1` で `target/debug` / `target/release` に置く (単体テストは DLL 不要)
- Hy-MT3 を実アプリで動かすには exe の隣の `llama\` に `llama-server.exe` と DLL が要る。開発時は `./scripts/windows/fetch-llama.ps1` で置く。同梱ファイルを変えたら `scripts/common/llama.ps1` の `$LlamaRuntimeFiles` と `wix/main.wxs` の Component `Llama` をそろえる
- パス長エラーが出たら `$env:CARGO_TARGET_DIR = "C:\b\lt"` のような短いパスを使う
- 用語集の退避・戻しを変えたら、FuguMT・quickmt・Hy-MT3 のモデルを取得済みの環境で `cargo test --test glossary_model -- --ignored --nocapture` も実行する (Hy-MT3 は環境変数 `LOKUTRANS_LLAMA` に `llama-server.exe` のパスが要る) (モデルが無ければ失敗する。無い場合はその旨を報告する)。リリース時は `release.ps1` が必ず実行する
- debug ビルド (`cargo run` / `cargo test`) のデータフォルダは製品版の `lokutrans` ではなく `lokutrans-dev`。設定・履歴・モデルは製品版と共有しないので、`glossary_model` が読むのも `%LOCALAPPDATA%\lokutrans-dev\models` (docs/dev/setup.md の「開発ビルドと製品版」)

## コーディング規約

規約は `.claude/rules/` (`comments.md` / `imports.md` / `typescript.md` / `docs.md`) に置き、対象ファイルを扱うときに自動で読み込まれる。品質チェックと CHANGELOG 追記はスキル `/check`・`/changelog` (`.claude/skills/`) で行う。共有の権限設定とフックは `.claude/settings.json`、個人用の上書きは `.claude/settings.local.json` (Git 管理外) に置く。

- Clippy は `all` と `pedantic` を warn、CI 相当では `-D warnings`。`Result` を返す公開関数は `# Errors`、panic し得るなら `# Panics` を書く
- `unsafe_code = "deny"`。局所許可は docs/dev/quality.md の「Lint 方針」に挙げたファイルのみ。新たに `unsafe` を足す場合は事前に相談する
- エラーは `thiserror` の型付きエラー (`crates/lokutrans/src/error.rs`, `crates/lokutrans-updater/src/error.rs`) で表す
- UI は文言から状態を推測しない。エンジンの状態は `EngineEvent` (`tone` など) で渡す
- 設定・用語集・履歴の保存は `persist` 経由 (一時ファイル + `fs::rename` で原子的差し替え)。直接 `fs::write` しない。履歴は DPAPI で暗号化して保存し、平文で書き出さない
- 依存を追加する場合は `deny.toml` のライセンス方針 (パーミッシブのみ、GPL / LGPL / MPL は不可) に合うか確認する。版はルートの `[workspace.dependencies]` に書き、クレート側は `xxx.workspace = true` (`windows` の features などはクレート側で足す)
- 警告やテストを `#[allow(...)]`・`#[ignore]` で黙らせない。必要と判断したら作業を止めて確認する。既存の `#[expect]` を含め、付けるときは `reason = "..."` が必須 (`allow_attributes_without_reason`)
- `unwrap` / `expect` は Clippy で警告になる (テストは除く)。build.rs のように panic で失敗を伝える箇所は `unwrap_or_else(|err| panic!(...))` で原因を添える

## ドキュメント同期

変更と同じブランチで対応する文書も更新する。対象の一覧は [docs/dev/contributing.md](docs/dev/contributing.md#ドキュメントの同期) にだけ置く (ここに表を複製しない)。書き足す文書の置き場所と文体は `.claude/rules/docs.md` に従う。

## Git

ブランチ名・ブランチの流れ・コミットメッセージ・PR の書き方は [docs/dev/contributing.md](docs/dev/contributing.md) に従う。

- ブランチは `develop` を checkout / pull せず、`git fetch origin develop` のうえ `origin/develop` から切る (`git switch -c <prefix>/<kebab-case> origin/develop`)。`main` はリリース用
- 新機能の prefix は `feat` ではなく `feature`。worktree の自動命名ブランチは最初のコミットの前に `git branch -m` で改める
- コミットメッセージは `種別: 日本語の要約` 形式 (種別は contributing.md の表)
- PR は `origin` (Gitea) で `develop` 向けに作り、Squash でマージする (本文は `.gitea/PULL_REQUEST_TEMPLATE.md` に沿う)。リリースの `release/v*` → `main` と `main` → `develop` は Merge Commit。`github` リモートへは指示がない限り push しない
- Git フックは `./scripts/windows/install-hooks.ps1` で有効化する (`scripts/git/hooks/`: pre-commit は `cargo fmt --check`、pre-push は `check.ps1`)。スキップは `LOKUTRANS_SKIP_HOOK=1`
- リリースは `scripts/windows/release.ps1` を使う (手順は docs/dev/release.md)

## 秘密情報

- 更新署名の秘密鍵 (`LOKUTRANS_SIGNING_KEY` が指すファイル) を平文でソースやログに置かない。`keys/update-signing/` には公開鍵 (`*.pub`) のみ置く
- `.env`・`*.key`・`~/.minisign/` は読まない (`.claude/settings.json` で拒否している)
