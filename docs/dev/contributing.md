# 開発の進め方 (Git 運用)

## Git 運用

### ブランチ

- 作業ブランチは最新の `origin/develop` から切り、Pull Request の向き先も `develop` にする。`main` へはリリースのときだけ、`release/v{version}` から取り込む ([ブランチの流れ](#ブランチの流れ))
- upstream は `develop` (`main`) にしない
- 1 ブランチ 1 目的にする。無関係な修正は別ブランチに分ける
- ブランチ名は `<prefix>/<kebab-case>`。後半は内容が分かる英小文字・数字・ハイフンで書く (例: `fix/update-signature-check`, `refactor/split-large-files`)
- prefix は次から選ぶ。新機能と既存機能の改善はどちらも `feature` を使う (`feat` / `update` は使わない)

| prefix | 用途 | コミットの Type |
| :--- | :--- | :--- |
| `feature` | 新機能・既存機能の変更 | `Feat` / `Update` |
| `fix` | 不具合修正 | `Fix` |
| `refactor` | 挙動を変えない内部の整理 | `Refactor` |
| `perf` | パフォーマンス改善 | `Perf` |
| `chore` | ビルド・依存・設定・開発環境 | `Chore` |
| `docs` | ドキュメント | `Docs` |
| `test` | テストの追加・修正 | `Test` |
| `security` | 脆弱性・防御の強化 | `Security` |
| `release` | `release/v{version}` の形式 | `Release` |

### ブランチの流れ

```text
feature/* (fix/* など)
  ↓ Squash
develop
  ↓ ブランチを切る
release/v{version}
  ↓ Merge Commit
main
  ↓ Merge Commit
develop
```

| 向き | マージ方法 | 内容 |
| :--- | :--- | :--- |
| 作業ブランチ → `develop` | Squash | 通常の変更。1 Pull Request が 1 コミットになる |
| `develop` → `release/v{version}` | ブランチを切る | リリース準備。バージョン更新と署名までをここで行う |
| `release/v{version}` → `main` | Merge Commit | リリースの取り込み。`main` はリリース済みの状態だけを持つ |
| `main` → `develop` | Merge Commit | `release/v{version}` のコミットと `main` の履歴を `develop` へ戻す |

- `release/v{version}` は `main` へ取り込んだ後に削除する。手順は [リリースと変更履歴](release.md) に従う
- `main` へ直接コミットしない。`develop` と `main` の差はリリース時の取り込みだけにする

### worktree

`git worktree` で作ったブランチは `<ユーザー名>/<作業名>` のような自動の名前が付く。そのまま使わず、最初のコミットの前に規約の名前へ改める。

```powershell
git fetch origin develop

# 新しくブランチを切る (develop を checkout しない)
git switch -c <prefix>/<kebab-case> origin/develop

# 自動命名のブランチを使う (origin/develop より進んでいないことを確認する)
git branch -m <prefix>/<kebab-case>
```

- `develop` は別の worktree が checkout していることがあるため、worktree 内で `develop` を切り替えて `git pull` しない。常に `git fetch` して `origin/develop` を起点にする
- 起点が古いときは、未 push に限り `git rebase origin/develop` で取り込む

### コミット

- コミットメッセージは `<Type>: <日本語の要約>`。Type は上表の `Feat` / `Update` / `Fix` / `Refactor` / `Perf` / `Test` / `Docs` / `Chore` / `Security` (リリースは `Release: v{version}`)
- 要約は体言止めで、不具合は症状と修正を書く。句点は付けない
- 1 コミット 1 目的にする。コードを変えたら、対応するテスト・ドキュメントと、[ドキュメントの同期](#ドキュメントの同期) の対象を同じコミットに含める
- 利用者に影響する変更は [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` に同じコミットで追記する。書き方は CHANGELOG.md 冒頭の規約に従う
- [Git フック](quality.md#git-フック) を有効にしておく。`--no-verify` や `LOKUTRANS_SKIP_HOOK` でのスキップは、原因が分かっていて Pull Request に理由を書けるときだけにする

### ドキュメントの同期

変更と同じブランチで、対応する文書も更新します。この表が同期の対象を定める唯一の場所です (CLAUDE.md や他の文書には複製しません)。

| 変更 | 更新先 |
| :--- | :--- |
| 利用者に見える変更 | [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` (スキル `/changelog`) |
| 挙動の説明が変わる | `docs/user/` の該当ページ |
| 「テキスト」「ファイル」の画面の配置・ボタンの文言、ファイル翻訳の流れ | `docs/user/images/` の SVG と、図の番号を説明する本文 (`usage.md`・`files.md`) |
| `crates/lokutrans/src/engine/models/spec.rs` の固定 revision・SHA-256 | [`docs/user/models.md`](../user/models.md) の表 (インストール済み環境で再取得が走る点にも注意) |
| ディレクトリ構成・アーキテクチャ | [構成とアーキテクチャ](architecture.md) の「ディレクトリ構成」「アーキテクチャ」 (書いたパスの実在は `cargo test` が確かめる。[品質チェック](quality.md)) |
| 画面へ送る Rust の型 (`webui/view*`) | `cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings` で `crates/lokutrans/ui/src/generated/` を書き出し直してコミット |
| `unsafe` を許可するファイル | [品質チェック](quality.md#lint-方針) の「Lint 方針」 |
| Git 運用 (ブランチ・コミット・PR・フック) | このページ |
| `.claude/` の構成 | [構成とアーキテクチャ](architecture.md) のディレクトリ構成 |

### Pull Request

- 作成前に [品質チェック](quality.md) を通す。通せなかった項目は本文に書く
- 向き先は `develop`。リリースのときだけ [ブランチの流れ](#ブランチの流れ) の向きに従う
- タイトルはコミットメッセージと同じ `<Type>: <日本語の要約>` にする。`develop` への Squash で、タイトルとその参照番号がコミットの件名、本文がコミットの本文になる。テンプレート (`.gitea/default_merge_message/SQUASH_TEMPLATE.md`) は件名だけを定める。本文は Gitea が Pull Request の本文と `Co-authored-by:` から組み立てるため、テンプレートに `${PullRequestDescription}` を入れると本文が二重になる。リリースの Merge Commit は `MERGE_TEMPLATE.md` が件名と本文 (Pull Request の本文) を定める
- 本文は [テンプレート](../../.gitea/PULL_REQUEST_TEMPLATE.md) に沿って書く。項目は次のとおり

| 項目 | 内容 |
| :--- | :--- |
| 概要 | 何を変えたか。不具合修正なら症状と原因 |
| 変更内容 | 具体的に変えた内容 |
| 動作確認 | 実行した品質チェックと手動確認の内容 |
| 備考 | 備考 |

- 本文がそのままコミットの本文になるため、Squash 後も履歴として読める内容にする
