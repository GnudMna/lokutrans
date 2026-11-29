# CLAUDE.md

Lokutrans は FuguMT / quickmt (CTranslate2) を使う完全ローカルの日英翻訳アプリ。Windows 専用のトレイ常駐 GUI で、Rust 1.100 / edition 2024。UI は WebView2 (wry + tao) で、画面は `crates/lokutrans/ui/` の Vite + TypeScript。

ビルド手順・ディレクトリ構成・アーキテクチャ・Git 運用・リリース手順は [docs/dev/](docs/dev/README.md)、利用者向けの説明は [docs/user/](docs/user/introduction.md) (概要は [README.md](README.md)) を参照する。ここには作業時に間違えやすい点だけを置く。

## 構成

- `Cargo.toml` — ワークスペースだけを定める (パッケージは持たない)。版・依存の版 (`[workspace.dependencies]`)・Lint 方針・プロファイルをここで共有し、各クレートは `workspace = true` で参照する
- `crates/lokutrans/` — 本体。`src/` がクレート (ライブラリ `lib.rs` + バイナリ `main.rs`)。`webui/` が UI (状態・操作・ウィンドウ)、`desktop/` がトレイ・ホットキー・クリップボード・ファイル翻訳のジョブなど画面に依存しない統合、`engine/` が判定・分割・推論・PDF 翻訳 (`engine/pdf/`)、`persist/` が原子的保存 (クレート非公開)
- `crates/lokutrans-updater/` — 更新の確認・検証・適用と更新プログラム (`lokutrans-updater.exe`。進行と成否の画面)。本体は `lokutrans::update` として再公開する。更新プログラムは `%TEMP%` へ単体でコピーして動かすため、本体のクレートや翻訳エンジンに依存させない。署名の公開鍵は同クレートの `build.rs` が埋め込む。リポジトリ直下での引数なしの `cargo build` / `test` / `clippy` は両方を対象にする
- `crates/lokutrans/tests/` — 本体の公開 API の結合テスト。実モデルは使わず、ファイル翻訳は `TranslatorService::with_stub_translator` の固定応答で通す (`glossary_model.rs` のみ実モデルを使う `#[ignore]`)。入力耐性は proptest (`robustness.rs` と各モジュールの `property_tests.rs`)
- `crates/lokutrans/ui/` — 画面 (Vite + TypeScript)。`ui/dist` を本体の build.rs が exe へ埋め込む
- `assets/`・`wix/`・`keys/`・`docs/`・`scripts/` — 両クレートや配布物で共有するため、リポジトリ直下に置く。cargo は直下で実行する (スクリプトも直下へ移ってから実行する)
- `docs/user/` — 利用者向けドキュメント (mdBook 原稿)。MSI / ポータブル ZIP に HTML で同梱する
- `docs/dev/` — 開発者向けドキュメント (通常の Markdown。配布物には同梱しない)
- `scripts/windows/` — 開発者向けエントリポイント (PowerShell 7)。実処理は `scripts/common/` に置く
- `keys/update-signing/` — 更新署名の公開鍵 (`*.pub`) のみ

## コマンド

```powershell
cd crates/lokutrans/ui; npm ci; npm run build; cd ../../..  # 画面のビルド。cargo の各コマンドより先に要る
cargo build                         # 初回は CTranslate2 をソースから組むため長い。cargo clean は避ける
cargo test --all-targets            # ユニット + 結合テスト (実モデル不要)
cargo test --test <名前>            # 結合テストを絞る
cargo clippy --all-targets -- -D warnings
cargo fmt

# 完了前の品質チェック一式 (fmt 検証 / clippy / cargo deny / test / doctest / doc)
./scripts/windows/check.ps1
```

- 変更後は最低限 `cargo fmt` と `cargo clippy --all-targets -- -D warnings` と `cargo test --all-targets` を通す。仕上げはスキル `/check` (`check.ps1`)
- Windows 以外ではコンパイルしない (`compile_error!`)
- 本体の build.rs が `ui/dist` を埋め込むので、無ければ先に `crates/lokutrans/ui/` で `npm ci` と `npm run build` を実行する。画面だけを直したときも `npm run build` してから cargo を実行する。画面に依存しない処理 (Win32・スレッド・文言) は `webui/` ではなく `desktop/` に置く
- Tauri は使わない (MPL-2.0 の依存を持ち `deny.toml` の方針に合わない)。npm 依存も同じ方針で、`crates/lokutrans/ui/scripts/check-licenses.mjs` で確かめる
- PDF 翻訳を実アプリで動かすには `pdfium.dll` が exe の隣に要る。開発時は `./scripts/windows/fetch-pdfium.ps1` で `target/debug` / `target/release` に置く (単体テストは DLL 不要)
- Hy-MT3 を実アプリで動かすには exe の隣の `llama\` に `llama-server.exe` と DLL が要る。開発時は `./scripts/windows/fetch-llama.ps1` で置く。同梱ファイルを変えたら `scripts/common/llama.ps1` の `$LlamaRuntimeFiles` と `wix/main.wxs` の Component `Llama` をそろえる
- パス長エラーが出たら `$env:CARGO_TARGET_DIR = "C:\b\lt"` のような短いパスを使う
- 用語集の退避・戻しを変えたら、FuguMT・quickmt・Hy-MT3 のモデルを取得済みの環境で `cargo test --test glossary_model -- --ignored --nocapture` も実行する (Hy-MT3 は環境変数 `LOKUTRANS_LLAMA` に `llama-server.exe` のパスが要る) (モデルが無ければ失敗する。無い場合はその旨を報告する)。リリース時は `release.ps1` が必ず実行する
- debug ビルド (`cargo run` / `cargo test`) のデータフォルダは製品版の `lokutrans` ではなく `lokutrans-dev`。設定・履歴・モデルは製品版と共有しないので、`glossary_model` が読むのも `%LOCALAPPDATA%\lokutrans-dev\models` (docs/dev/setup.md の「開発ビルドと製品版」)

## コーディング規約

規約は `.claude/rules/` (`comments.md` / `imports.md` / `typescript.md` / `docs.md`) に置き、対象ファイルを扱うときに自動で読み込まれる。品質チェックと CHANGELOG 追記はスキル `/check`・`/changelog` (`.claude/skills/`) で行う。共有の権限設定は `.claude/settings.json`、個人用の上書きは `.claude/settings.local.json` (Git 管理外) に置く。

- Clippy は `all` と `pedantic` を warn、CI 相当では `-D warnings`。`Result` を返す公開関数は `# Errors`、panic し得るなら `# Panics` を書く
- `unsafe_code = "deny"`。局所許可は docs/dev/quality.md の「Lint 方針」に挙げたファイルのみ。新たに `unsafe` を足す場合は事前に相談する
- エラーは `thiserror` の型付きエラー (`crates/lokutrans/src/error.rs`, `crates/lokutrans-updater/src/error.rs`) で表す
- UI は文言から状態を推測しない。エンジンの状態は `EngineEvent` (`tone` など) で渡す
- 設定・用語集・履歴の保存は `persist` 経由 (一時ファイル + `fs::rename` で原子的差し替え)。直接 `fs::write` しない。履歴は DPAPI で暗号化して保存し、平文で書き出さない
- 依存を追加する場合は `deny.toml` のライセンス方針 (パーミッシブのみ、GPL / LGPL / MPL は不可) に合うか確認する。版はルートの `[workspace.dependencies]` に書き、クレート側は `xxx.workspace = true` (`windows` の features などはクレート側で足す)
- 警告やテストを `#[allow(...)]`・`#[ignore]` で黙らせない。必要と判断したら作業を止めて確認する

## ドキュメント同期

変更と同じブランチで、対応する文書も更新する。

| 変更 | 更新先 |
| :--- | :--- |
| 利用者に見える変更 | [CHANGELOG.md](CHANGELOG.md) の `Unreleased` (スキル `/changelog`) |
| 挙動の説明が変わる | `docs/user/` の該当ページ |
| `crates/lokutrans/src/engine/models/spec.rs` の固定 revision・SHA-256 | `docs/user/models.md` の表 (インストール済み環境で再取得が走る点にも注意) |
| ディレクトリ構成・アーキテクチャ | docs/dev/architecture.md の「ディレクトリ構成」「アーキテクチャ」 |
| 画面へ送る Rust の型 (`webui/view*`) | `cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings` で `crates/lokutrans/ui/src/generated/` を書き出し直してコミット |
| `unsafe` を許可するファイル | docs/dev/quality.md の「Lint 方針」 |
| Git 運用 (ブランチ・コミット・PR・フック) | docs/dev/contributing.md |
| `.claude/` の構成 | この CLAUDE.md と docs/dev/architecture.md のディレクトリ構成 |

## Git

ブランチ名 (prefix の一覧)・ブランチの流れ・コミットメッセージ・PR の書き方は [docs/dev/contributing.md](docs/dev/contributing.md) に従う。

- ブランチは `develop` を checkout / pull せず、`git fetch origin develop` のうえ `origin/develop` から切る (`git switch -c <prefix>/<kebab-case> origin/develop`)。`main` はリリース用
- ブランチ名: `feature/...` / `fix/...` / `refactor/...` / `perf/...` / `chore/...` / `docs/...` / `test/...` / `security/...` / `release/v{version}`。新機能の prefix は `feat` ではなく `feature`。worktree の自動命名ブランチは最初のコミットの前に `git branch -m` で改める
- コミットメッセージは `種別: 日本語の要約` 形式。種別は `Feat` / `Fix` / `Update` / `Refactor` / `Perf` / `Test` / `Docs` / `Chore` / `Security` / `Release`
- PR は `origin` (Gitea) で `develop` 向けに作り、Squash でマージする (本文は `.github/PULL_REQUEST_TEMPLATE.md` に沿う)。リリースの `release/v*` → `main` と `main` → `develop` は Merge Commit。`github` リモートへは指示がない限り push しない
- Git フックは `./scripts/windows/install-hooks.ps1` で有効化する (`scripts/git/hooks/`: pre-commit は `cargo fmt --check`、pre-push は `check.ps1`)。スキップは `LOKUTRANS_SKIP_HOOK=1`
- リリースは `scripts/windows/release.ps1` を使う (手順は docs/dev/release.md)

## 秘密情報

- 更新署名の秘密鍵 (`LOKUTRANS_SIGNING_KEY` が指すファイル) を平文でソースやログに置かない。`keys/update-signing/` には公開鍵 (`*.pub`) のみ置く
- `.env`・`*.key`・`~/.minisign/` は読まない (`.claude/settings.json` で拒否している)
