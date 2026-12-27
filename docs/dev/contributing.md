# 開発の進め方 (Git 運用)

## Git 運用

### ブランチ

- 作業ブランチは最新の `origin/develop` から切り、Pull Request の向き先も `develop` にします。`main` へはリリースのときだけ、`release/v{version}` から取り込みます ([ブランチの流れ](#ブランチの流れ))
- upstream は `develop` (`main`) にしません
- 1 ブランチ 1 目的にします。無関係な修正は別ブランチに分けます
- ブランチ名は `<prefix>/<kebab-case>` です。後半は内容が分かる英小文字・数字・ハイフンで書きます (例: `fix/update-signature-check`, `refactor/split-large-files`)
- prefix は次から選びます。新機能と既存機能の改善はどちらも `feature` を使います (`feat` / `update` は使わない)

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

- `release/v{version}` は `main` へ取り込んだ後に削除します。手順は [リリースと変更履歴](release.md) に従います
- `main` へ直接コミットしません。`develop` と `main` の差はリリース時の取り込みだけにします

### worktree

`git worktree` で作ったブランチは `<ユーザー名>/<作業名>` のような自動の名前が付きます。そのまま使わず、最初のコミットの前に規約の名前へ改めます。

```powershell
git fetch origin develop

# 新しくブランチを切る (develop を checkout しない)
git switch -c <prefix>/<kebab-case> origin/develop

# 自動命名のブランチを使う (origin/develop より進んでいないことを確認する)
git branch -m <prefix>/<kebab-case>
```

- `develop` は別の worktree が checkout していることがあるため、worktree 内で `develop` を切り替えて `git pull` しません。常に `git fetch` して `origin/develop` を起点にします
- 起点が古いときは、未 push に限り `git rebase origin/develop` で取り込みます

### コミット

- コミットメッセージは `<Type>: <日本語の要約>` です。Type は上表の `Feat` / `Update` / `Fix` / `Refactor` / `Perf` / `Test` / `Docs` / `Chore` / `Security` です (リリースは `Release: v{version}`)
- 要約は体言止めで、不具合は症状と修正を書きます。句点は付けません
- 1 コミット 1 目的にします。コードを変えたら、対応するテスト・ドキュメントと、[ドキュメントの同期](#ドキュメントの同期) の対象を同じコミットに含めます
- 利用者に影響する変更は [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` に同じコミットで追記します。書き方は [変更履歴の書き方](release.md#変更履歴の書き方) に従います
- [Git フック](quality.md#git-フック) を有効にしておきます。`--no-verify` や `LOKUTRANS_SKIP_HOOK` でのスキップは、原因が分かっていて Pull Request に理由を書けるときだけにします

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
| 依存の追加・更新 | [重複バージョンの記録](quality.md#重複バージョンの記録) の時点・版・表 (`cargo deny --all-features check bans` と比べる) |
| 同梱する第三者素材 (C / C++ ライブラリ・PDFium・llama.cpp・mdBook) の版や構成 | `scripts/templates/` の表示と、[同梱する第三者素材とライセンス](scripts.md#同梱する第三者素材とライセンス) の表 |
| 前提のツールの版 (Rust・Node.js・pnpm など) | [環境構築とビルド](setup.md#前提環境)。Rust と Node.js は [README.md](../../README.md) の「ソースからビルド」、Rust は [CLAUDE.md](../../CLAUDE.md) も |
| `unsafe` を許可するファイル | [品質チェック](quality.md#lint-方針) の「Lint 方針」 |
| Git 運用 (ブランチ・コミット・PR・フック) | このページ |
| `.claude/` の構成 | [構成とアーキテクチャ](architecture.md) のディレクトリ構成 |

### Pull Request

- 作成前に [品質チェック](quality.md) を通します。通せなかった項目は本文に書きます
- 向き先は `develop` です。リリースのときだけ [ブランチの流れ](#ブランチの流れ) の向きに従います
- タイトルはコミットメッセージと同じ `<Type>: <日本語の要約>` にします。`develop` への Squash で、タイトルとその参照番号がコミットの件名、本文がコミットの本文になります。テンプレート (`.gitea/default_merge_message/SQUASH_TEMPLATE.md`) は件名だけを定めます。本文は Gitea が Pull Request の本文と `Co-authored-by:` から組み立てるため、テンプレートに `${PullRequestDescription}` を入れると本文が二重になります。リリースの Merge Commit は `MERGE_TEMPLATE.md` が件名と本文 (Pull Request の本文) を定めます
- 本文は [テンプレート](../../.gitea/PULL_REQUEST_TEMPLATE.md) に沿って書きます。項目は次のとおりです

| 項目 | 内容 |
| :--- | :--- |
| 概要 | 何を変えたか。不具合修正なら症状と原因 |
| 変更内容 | 具体的に変えた内容 |
| 動作確認 | 実行した品質チェックと手動確認の内容 |
| 備考 | 備考 |

- 本文がそのままコミットの本文になるため、Squash 後も履歴として読める内容にします
