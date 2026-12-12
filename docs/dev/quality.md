# 品質チェック

一括実行:

```powershell
./scripts/windows/check.ps1
# 作業中は origin/develop からの変更に関係するレーンだけに絞れる (PR 前・リリース前は -Quick なしで通す)
./scripts/windows/check.ps1 -Quick
```

`check.ps1` は、まず画面をビルドします (直下で `pnpm install --frozen-lockfile`、`crates/lokutrans/ui/` で npm 依存のライセンス確認 (ワークスペース全体)・型検査・`vite build`。`scripts/common/ui-frontend.ps1`)。build.rs が `ui/dist` を埋め込むため、またレーンの中で `node_modules` を書き換えないため、レーンより先に済ませます。

続いて、互いに依存しない項目を 3 つのレーンに分けて並列に実行します (`scripts/common/parallel.ps1`)。レーンの中は直列で、最初の失敗で止まります。

| レーン | 内容 |
| :--- | :--- |
| `supply` | rustfmt 検証 (`cargo fmt --check`)、`check.ps1` のヘルパーのテスト (`scripts/tests/check-helpers.tests.ps1`)、`deny.toml` の `allow` と `about.toml` の `accepted` の一致検証 (`scripts/common/check-license-sync.ps1`)、`native-notices.txt` と `Cargo.lock` の版の一致検証 (`scripts/common/check-native-notices.ps1`。[版の検証](scripts.md#同梱する第三者素材とライセンス))、`cargo deny check` |
| `rust` | 画面の型 (`crates/lokutrans/ui/src/generated/`) の最新性、Clippy (`-D warnings`)、`cargo test --all-targets`、`cargo test --doc`、`cargo doc --no-deps` (警告をエラー)。target ディレクトリのロックを取り合うため 1 つのレーンにまとめています |
| `node` | 画面の整形検証・ESLint・Stylelint・テスト (`pnpm run format:check`・`pnpm run lint`・`pnpm run lint:css`・`pnpm run test`)、リポジトリ全体の Markdown の書式 (`pnpm run lint:md`。markdownlint-cli2)、未使用の export・ファイル・依存 (`pnpm run knip`)、npm 依存の脆弱性 (`pnpm run audit:deps`。high 以上で失敗) |

- 各レーンの出力には `[レーン名]` が付きます。1 つのレーンが失敗しても他のレーンは最後まで実行し、失敗したレーンをまとめて報告します
- Cargo.lock の更新漏れを検出するため、`cargo` は `--locked` で実行します
- doctest は Clippy の対象外のため、`lib.rs` の `#![doc(test(attr(deny(warnings))))]` で警告をエラーにしています
- `cargo deny` と `pnpm run audit:deps` は通信が要り、新しい勧告の公開で変更と無関係に失敗することがあります
- 結合テストは実モデルを使わず、判定から用語集・文分割・結合までの推論経路と、テキスト・Markdown・字幕・HTML・MHTML・Word の読み込みから保存までを覆います

`-Quick` は、基準ブランチ (`origin/develop` など) との分岐点以降の変更 (未コミット・未追跡を含む) からレーンを絞ります (`scripts/common/changed-files.ps1`)。変更ファイルを判定できないときは全レーンを実行します。

| 変更したファイル | 実行するレーン |
| :--- | :--- |
| Rust だけに効くファイル (`.rs`・`Cargo.*`・`clippy.toml` など) | `supply`・`rust` (`node` を省く) |
| npm だけに効くファイル (ESLint・knip などの設定、画面のテスト) | `node` (`supply`・`rust` を省く) |
| どちらとも言えないファイル (画面のソース・Markdown など) | すべて |

テストを書くときの補助:

- 実モデルを使わない結合テストは `crates/lokutrans/tests/flow/` に置き、`main.rs` からモジュールとして読み込みます。`tests/` 直下のファイルはそれぞれ別のバイナリになり、`CTranslate2` などを毎回リンクするためです。絞り込みは `cargo test --test flow <モジュール名>::` です。`main.rs` の `mod` には `#[cfg(test)]` を付けます (`#[test]` の外の補助関数でも `unwrap` / `expect` を許可するため。[Lint 方針](#lint-方針))
- [構成とアーキテクチャ](architecture.md) に書いたパスは `tests/flow/architecture_doc.rs` が実在を確かめます。構成図 (見出し「ディレクトリ構成」の直後のコードブロック)・本文のバッククォートで囲んだパス (`/` で終わるか既知の拡張子を持つもの)・相対リンクが対象で、実在は Git が管理するファイル (`git ls-files`) で判定します (新しいファイルは `git add` するまで無い扱いです)。本文のパスは末尾一致で調べるため、移動を検出したいパスは親フォルダから書きます。データフォルダに実行時に作られるパスは同ファイルの `RUNTIME_PATHS` に足します
- 一時ファイルはライブラリ側の `test_support::TempDir` を使います。テストが失敗しても片付きます
- 通信はローカル HTTP のモックで再現します (更新は `crates/lokutrans-updater/src/mock.rs`、モデル取得は `engine/models/hub` のテスト内サーバ)
- 文言や通知の出し分けは副作用のない関数に切り出してテストします (`desktop/update.rs` の `UpdateFeedback` など)
- 画面 (`crates/lokutrans/ui/`) の状態に依存する判定 (キー操作の振り分け・入力欄へ反映するかなど) は、DOM に触れない関数として `crates/lokutrans/ui/src/main-logic.ts` などの `*-logic.ts` に切り出し、`crates/lokutrans/ui/test/*.test.ts` で確かめます。Node 標準のテストランナー (`node --test`) が型を除いて `.ts` を直接読みます (Node.js 26 以降)。相対 import は拡張子 `.ts` まで書きます (Node が拡張子なしを解決できないため。`tsconfig.json` の `allowImportingTsExtensions` と Vite が受け付けます)
- 画面の描画と操作 (`file.ts` / `history.ts` / `glossary.ts` / `settings.ts` / `main.ts`) は、`crates/lokutrans/ui/test/dom-harness.ts` が `index.html` を happy-dom (開発用依存。`check-licenses.mjs` の許可リスト内) へ読み込み、`*.test.ts` が状態を渡して DOM を調べ、クリックやキー操作で送られる `call` の引数を確かめます。画面のモジュールは読み込み時に要素を引くため、`installDom()` のあとに動的 `import` します。状態の見本は `generated/` の型を満たす形で作ります (型が変わればテストの型検査が落ちます)
- 画面が送る操作 (`call` / `act`) は `crates/lokutrans/ui/test/fixtures/ipc-messages.json` に見本を置きます。`ipc-contract.test.ts` がソースの呼び出しと見本を突き合わせ、`src/webui/ipc.rs` のテストが同じ見本を `UiMessage` として読みます。操作を足す・引数名を変えるときは見本も直します
- 画面が受け取る状態の型 (`crates/lokutrans/ui/src/generated/`) は、`webui/view.rs` などの Rust の型から [ts-rs](https://crates.io/crates/ts-rs) (MIT) で生成します。ts-rs は optional な依存で、feature `ts-export` のときだけ組み込むため、製品のビルドには入りません。Rust の型や serde の名前を変えたら `cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings` で書き出し直し、`crates/lokutrans/ui/src/generated/` をコミットします (`state.ts` は画面が使う型を公開するだけで、手では書きません)。書き出し先と大きい整数の扱いは `.cargo/config.toml` の `[env]` が決めます。`check.ps1` は書き出し直して差分が出ないことを確かめます。画面へ送る文字列は、`&'static str` ではなく serde の enum で持ち、TypeScript の union にします
- UI は、画面へ送る状態 (`webui/view.rs`)・画面から届く操作の読み取り (`webui/ipc.rs`)・画面の配信 (`webui/assets.rs`) を単体テストで確かめます。画面そのものを動かして確かめるときは、環境変数 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` を付けて debug ビルドを起動し、Chrome DevTools Protocol で操作できます
- ファイル翻訳の結合テストは `TranslatorService::with_stub_translator` で固定応答の翻訳器を使います。判定・分割・用語集・記法の退避と復元は本番と同じ経路を通り、モデルの取得と推論だけが入れ替わります (`crates/lokutrans/tests/flow/file_translation.rs`)
- パーサの入力耐性は [proptest](https://crates.io/crates/proptest) の性質テストで確かめます。任意のバイト列・文字列で panic しないこと、文字コードや行構成の往復で内容が変わらないことを、各モジュールの `property_tests.rs` と `crates/lokutrans/tests/flow/robustness.rs` に置きます。試行数は `check` で数秒に収まる量にしてあり、探索を広げるときは各ファイルの `CASES` を一時的に増やします。失敗した入力は `proptest-regressions/` に保存されるので、原因を直したら回帰テストとしてコミットします
- 実モデルでしか確かめられない挙動は `#[ignore]` のテストにします。用語集のプレースホルダが各系統のモデル (`FuguMT` / `quickmt` / Hy-MT3) を通って指定訳に戻るかは `crates/lokutrans/tests/glossary_model.rs` で系統ごとに確かめます。用語集の退避・戻しや推論経路を変えたら、全系統のモデルを取得済みの環境で `cargo test --test glossary_model -- --ignored --nocapture` を実行してください。Hy-MT3 はテストの実行ファイルの隣に `llama-server.exe` が無いため、`fetch-llama.ps1` で取得したうえで環境変数 `LOKUTRANS_LLAMA` にそのパスを入れます ([llama.cpp](scripts.md#llamacpp-llama)) (モデルが無ければ取得せずに失敗します。テストは debug ビルドなので、製品版ではなく `%LOCALAPPDATA%\lokutrans-dev\models` を見ます。[開発ビルドと製品版](setup.md#開発ビルドと製品版))。CI が無いため、リリース時は [`release.ps1`](release.md#リリーススクリプト-releaseps1) が品質チェックの後に必ず実行します

個別実行:

```powershell
./scripts/windows/format.ps1
./scripts/windows/clippy.ps1
./scripts/windows/test.ps1
cargo deny --all-features check
```

`check` は [`deny.toml`](../../deny.toml) に従い、依存の脆弱性・yanked crate・取得元に加え、商用利用可能なパーミッシブライセンスのみを許可します。GPL / LGPL / MPL などのコピーレフトは拒否します。画面 (`crates/lokutrans/ui/`) の npm 依存も同じ方針で、`crates/lokutrans/ui/scripts/check-licenses.mjs` が `pnpm licenses list` の結果を確かめます (Vite 8 は MPL-2.0 の lightningcss に依存するため、Vite 7 に留めています)。TypeScript は、typescript-eslint が TypeScript 7 (ネイティブ版。従来の JS API を持たない) に対応するまで 6 系に留めています。配布物の利用者向けドキュメントに含める mdBook のテーマ (MPL-2.0) だけは例外です ([同梱する第三者素材とライセンス](scripts.md#同梱する第三者素材とライセンス))。

## Git フック

`./scripts/windows/install-hooks.ps1` で Git フック (`scripts/git/hooks/`) を有効にします ([スクリプト](scripts.md))。`pre-commit` が `cargo fmt --check`、`pre-push` が push 前に `check` を実行します。スキップは環境変数 `LOKUTRANS_SKIP_HOOK=1` (pre-commit / pre-push)、または `--no-verify` です。

## 保守放棄の検知と ignore

`unmaintained = "all"` で、直接依存だけでなく推移依存の保守放棄 (RUSTSEC の unmaintained) も検知します。避けられない警告は、`deny.toml` の `[advisories]` の `ignore` に `{ id = "RUSTSEC-...", reason = "..." }` の形で理由付きで入れます。解消できるものは依存の更新で外します。現状の `ignore` は次の 1 件です。

- `RUSTSEC-2026-0543` — `pdfium-render` が `chrono` に無条件で依存するため回避できません (`chrono` は注釈の日付 API 用で、lokutrans はその API を使いません)。上流で `chrono` が optional になるか別のクレートへ替わったら外します

## 重複バージョンの記録

`multiple-versions = "warn"` は `check` を止めないため、重複が増えても見逃しやすくなります。ct2rs・allsorts・whatlang・WebView2 周りの重複は避けにくいので、現状を次に控えます。`cargo update` や依存の追加・更新のあとに `cargo deny --all-features check bans` を実行し、この表と比べて増減を確かめてください。増えた場合は、導入元の更新で解消できないかを先に調べます。

2026-12-03 時点 (wry 0.58 / tao 0.38 / tray-icon 0.28 / ct2rs 0.11 / `x86_64-pc-windows-msvc`、`Cargo.lock` の版):

| クレート | 版 | 主な導入元 |
| :--- | :--- | :--- |
| `foldhash` | 0.1.5 / 0.2.0 | 0.1: `hashbrown` 0.15 (`whatlang`)、0.2: `cxx` (`ct2rs-sys`) |
| `getrandom` | 0.2.17 / 0.4.3 | 0.2: `ring`、0.4: `lokutrans`・`lopdf`・`rand`・`zip` |
| `hashbrown` | 0.15.5 / 0.17.2 | 0.15: `whatlang`、0.17: `indexmap` |
| `itertools` | 0.14.0 / 0.15.0 | 0.14: `allsorts`、0.15: `pdfium-render`・`prost-derive` |
| `miniz_oxide` | 0.8.9 / 0.9.1 | 0.8: `png`、0.9: `flate2` |
| `syn` | 2.0.119 / 3.0.10 | 2: `windows-implement`・`prost-derive` など、3: `serde_derive`・`thiserror-impl` など |
| `windows-link` | 0.2.1 / 0.101.0 | 0.2: `windows-sys` 0.61・`windows-core` 0.62 ほか、0.101: `windows-sys` 0.101 |
| `windows-sys` | 0.59.0 / 0.61.2 / 0.101.0 | 0.59: `global-hotkey` (0.11.0 が最新)、0.61: `tray-icon`・`arboard`・`rfd` ほか多数、0.101: `anstream` (`env_logger`) |

## Lint 方針

[`Cargo.toml`](../../Cargo.toml) の `[workspace.lints]` で設定し、両クレートが `[lints] workspace = true` で使います。

- `unsafe_code = "deny"` です。局所的に許可するのは次のファイルだけです
  - `engine/models/disk.rs` — 配置先の空き容量確認
  - `engine/translator/infer/cpu.rs` — 推論スレッド数を決める P コア数の取得 (`GetLogicalProcessorInformationEx`)
  - `engine/translator/infer/llama/job.rs` — 本体が異常終了しても `llama-server.exe` を残さないジョブオブジェクト (`CreateJobObjectW` / `AssignProcessToJobObject`)
  - `persist/dpapi.rs` — 履歴を暗号化する DPAPI (`CryptProtectData` / `CryptUnprotectData`)
  - `desktop/clipboard.rs` — クリップボード世代番号
  - `desktop/wakeup.rs` — 多重起動の名前付きミューテックスと表示依頼の名前付きイベント
  - `desktop/message_box.rs` — 起動を続けられないときの警告 (`MessageBoxW`)
  - `desktop/foreground.rs` — キー入力を偽装しないウィンドウの前面化 (`SetForegroundWindow`)
  - 更新処理のクレート (`crates/lokutrans-updater/src/`)
    - `replace.rs` — プロセスの実行ファイルのパス取得と、差し替え中を示す名前付きミューテックス
    - `system_exe.rs` — `msiexec` / `cmd.exe` などを起動するためのシステムフォルダ取得
    - `named_event.rs` — 本体と更新プログラムの間の名前付きイベント (終了の依頼・起動完了の通知)
    - `resident.rs` — 常駐アプリのプロセス待機と、多重起動検出のミューテックスの有無の確認
    - `msi.rs` — 導入済みの製品のインストール先の取得 (`MsiEnumRelatedProductsW` / `MsiGetProductInfoW`)
    - `installed.rs` — 実行ファイルの版情報の読み取り (`GetFileVersionInfoW`)
    - `app/dialog.rs` — 更新画面 (`TaskDialogIndirect` の実行時取得とコールバック)
- Clippy `all` と `pedantic` を warn にします。ドキュメントでは要約段落の長さ、`Result` / panic 経路の節を必須にします。加えて次を warn にしています
  - `unwrap_used` / `expect_used` — panic の経路を増やさないためです。テスト (`#[test]` と `#[cfg(test)]` の中) では [`clippy.toml`](../../clippy.toml) の `allow-unwrap-in-tests` / `allow-expect-in-tests` で許可します。build.rs のように panic で失敗を伝える箇所は `unwrap_or_else(|err| panic!("...: {err}"))` で原因を添えます
  - `allow_attributes_without_reason` — `#[allow]` / `#[expect]` には `reason = "..."` で理由を書きます
  - `undocumented_unsafe_blocks` — `unsafe` ブロックの直前に `// SAFETY:` で安全な理由を書きます
- `doc_markdown` が製品名 (WebView / WebView2) を識別子とみなさないよう、[`clippy.toml`](../../clippy.toml) の `doc-valid-idents` に足しています
- `dead_code` を効かせるため、`lib.rs` では外部 (バイナリと `tests/`) が使うものだけを `pub` にします。`config` `engine` `error` `glossary` `history` は非公開モジュールで、必要な型・関数だけを `lib.rs` から `pub use` します。外部から参照しなくなった再エクスポートは外し、触ったモジュールから `pub(crate)` へ下げてください
