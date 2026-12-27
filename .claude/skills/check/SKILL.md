---
name: check
description: 品質チェック一式 (scripts/windows/check.ps1) を実行し、失敗した項目を直して通るまで繰り返す。作業の完了前・コミットや PR の前に品質チェックを通すとき、または「check して」「品質チェックを通して」と頼まれたときに使う
---

# 品質チェック

`./scripts/windows/check.ps1` を実行し、失敗を直して全項目を通す。項目の内容は [品質チェック](../../../docs/dev/quality.md) に従う。

## 実行

- PowerShell ツール (PowerShell 7) で、リポジトリのルートから実行する。初回ビルドを含むと長いため `timeout` は 600000 にし、超えそうなら `run_in_background` で実行する
- パス長エラーで CTranslate2 のビルドが失敗したときは、`$env:CARGO_TARGET_DIR = "C:\b\lt"; ./scripts/windows/check.ps1` のように短いパスで再実行する
- `cargo clean` はしない (CTranslate2 の再ビルドで大幅に時間がかかる)

```powershell
./scripts/windows/check.ps1
```

- 直している途中の再確認は `-Quick` (`origin/develop` からの変更に関係するレーンだけ) でよい。完了の報告の前には `-Quick` なしで全項目を通す

## 失敗したとき

`check.ps1` は画面のビルドのあと `supply` / `rust` / `node` のレーンを並列に実行し、各レーンは最初の失敗で止まる (出力の行頭の `[レーン名]` で見分ける)。出力から失敗した項目を特定し、次のとおり直してから、その項目だけを再実行して確認する。通ったら `check.ps1` 全体を再実行する。

| 失敗した項目 | 直し方 | 項目だけの確認 |
| :--- | :--- | :--- |
| 画面のビルド | 型エラーは `crates/lokutrans/ui/src/` を直す。npm 依存のライセンス違反は直さずにユーザーへ報告する | `crates/lokutrans/ui/` で `pnpm run typecheck` / `pnpm run licenses` / `pnpm run build` |
| 画面の整形 | `crates/lokutrans/ui/` で `pnpm run format` | `crates/lokutrans/ui/` で `pnpm run format:check` |
| 画面の ESLint・Stylelint・テスト | 指摘の原因をコードで直す (`eslint-disable`・`stylelint-disable` で黙らせない)。テストの失敗は `crates/lokutrans/ui/src/` の原因を直す | `crates/lokutrans/ui/` で `pnpm run lint` / `pnpm run lint:css` / `pnpm run test` |
| 画面の型の最新性 | `check.ps1` が書き出し直しているので、`crates/lokutrans/ui/src/generated/` の差分が Rust の型の変更と合うかを確かめて変更に含める | `cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings` のあと `git diff` |
| Markdown | `pnpm run lint:md:fix` で直し、残りは手で直す (規約は `.claude/rules/docs.md`)。ルールを無効にしない | 直下で `pnpm run lint:md` |
| knip | 使われていない export・ファイル・依存を消す | 直下で `pnpm run knip` |
| npm 依存の脆弱性 | 直さずにユーザーへ報告する (依存の更新は判断が要る) | 直下で `pnpm run audit:deps` |
| コード整形 | `cargo fmt` | `cargo fmt --check` |
| Clippy | 警告の原因をコードで直す。ドキュメント系 (`missing_errors_doc` など) は `.claude/rules/comments.md` に従って書く | `cargo clippy --all-targets -- -D warnings` |
| スクリプトのヘルパーのテスト | `scripts/common/` の原因を直す | `pwsh -NoProfile -File scripts/tests/check-helpers.tests.ps1` |
| 許可ライセンスの一致・C / C++ ライブラリの表示の版 | 直さずにユーザーへ報告する (ライセンスの確認が要る) | `pwsh -NoProfile -File scripts/common/check-license-sync.ps1` / `check-native-notices.ps1` |
| サプライチェーン監査 | 直さずにユーザーへ報告する (依存・`deny.toml` の変更は判断が要る) | `cargo deny --all-features check` |
| テスト | 失敗の原因を直す | `cargo test --test flow <モジュール>::` や `cargo test <テスト名>` で絞る |
| doctest | 失敗の原因を直す | `cargo test --doc` |
| ドキュメント生成 | rustdoc の警告 (リンク切れなど) を直す | `$env:RUSTDOCFLAGS = '-D warnings'; cargo doc --no-deps` |

次はしない。

- `#[allow(...)]`・`#[ignore]` などで警告やテストを黙らせる。必要だと判断したら、作業を止めてユーザーに確認する
- テストの期待値を、原因を確かめないまま実装に合わせて書き換える
- 新たな `unsafe` で警告を回避する (事前に相談が要る)
- 同じ失敗を 3 回直しても通らないまま続ける。その時点で状況を報告して判断を仰ぐ

## 実モデルのテスト

用語集の退避・戻し (`crates/lokutrans/src/glossary.rs` や推論経路での適用) を変えたときは、`check.ps1` に加えて次も実行する。モデルが未取得なら失敗するので、その場合は実行できなかったことを報告する。

```powershell
cargo test --test glossary_model -- --ignored --nocapture
```

## 報告

最後に次を簡潔に報告する。

- 結果 (全項目成功 / 失敗した項目とエラー)
- 直した内容 (ファイルと理由)
- 実行しなかった項目と理由
