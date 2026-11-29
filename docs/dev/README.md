# 開発ガイド

Lokutrans の開発者向けドキュメントです。利用者向けの説明は [docs/user/](../user/introduction.md) (概要は [README.md](../../README.md))、変更履歴は [CHANGELOG.md](../../CHANGELOG.md) を参照してください。

| ページ | 内容 |
| :--- | :--- |
| [環境構築とビルド](setup.md) | 前提環境・ビルド・プロファイル・開発ビルドと製品版の違い・パス長の回避 |
| [開発の進め方 (Git 運用)](contributing.md) | ブランチ・ブランチの流れ・worktree・コミット・Pull Request |
| [品質チェック](quality.md) | `check.ps1` の内容・テストの書き方・Lint 方針 |
| [スクリプトと同梱文書](scripts.md) | 開発用スクリプト・MSI / ポータブル ZIP の作成・同梱文書・第三者素材のライセンス |
| [構成とアーキテクチャ](architecture.md) | ディレクトリ構成・起動から翻訳・更新までの流れ・設定などの保存 |
| [リリースと変更履歴](release.md) | `release.ps1` の手順と前提・手動で残る作業・更新署名鍵 |
| [モデル (開発時)](models.md) | 固定 revision・自分で変換する手順 |
| [トラブルシューティング](troubleshooting.md) | ビルド・実行時によくある問題 |

## 開発の流れ

1. `origin/develop` を取得し、そこから作業ブランチを切る (`git fetch origin develop` のうえ `git switch -c <prefix>/<kebab-case> origin/develop`)。ブランチ名は `feature/...` / `fix/...` / `refactor/...` / `chore/...` / `docs/...` (リリースは `release/v{version}`)
2. 変更したら最低限 `cargo fmt`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all-targets` を通す。仕上げに `./scripts/windows/check.ps1`
3. 利用者に見える変更は [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` に追記する (`Added` / `Changed` / `Fixed` / `Security` など。書き方は CHANGELOG.md 冒頭の記載規約に従う)。挙動の説明が変わるなら `docs/user/` も直す。構成やアーキテクチャが変わったら [ディレクトリ構成](architecture.md#ディレクトリ構成) と [アーキテクチャ](architecture.md#アーキテクチャ) も直す
4. コミットメッセージは `種別: 日本語の要約`。種別は `Feat` / `Fix` / `Update` / `Refactor` / `Perf` / `Test` / `Docs` / `Chore` / `Security` / `Release`
5. `origin` (Gitea) で `develop` 向けの PR を作る (Squash でマージ)。`main` はリリース用。詳細は [開発の進め方](contributing.md)

依存を追加するときは [`deny.toml`](../../deny.toml) のライセンス方針に合うか確かめてください。`unsafe` を新たに使う場合は [Lint 方針](quality.md#lint-方針) の許可リストに加える必要があり、事前に相談してください。
