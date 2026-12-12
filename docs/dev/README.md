# 開発ガイド

Lokutrans の開発者向けドキュメントです。利用者向けの説明は [docs/user/](../user/introduction.md) (概要は [README.md](../../README.md))、変更履歴は [CHANGELOG.md](../../CHANGELOG.md) を参照してください。

| ページ | 内容 |
| :--- | :--- |
| [環境構築とビルド](setup.md) | 前提環境・ビルド・プロファイル・開発ビルドと製品版の違い・パス長の回避 |
| [開発の進め方 (Git 運用)](contributing.md) | ブランチ・ブランチの流れ・worktree・コミット・Pull Request |
| [品質チェック](quality.md) | `check.ps1` の内容・テストの書き方・Lint 方針 |
| [スクリプトと同梱文書](scripts.md) | 開発用スクリプト・MSI / ポータブル ZIP の作成・同梱文書・第三者素材のライセンス |
| [構成とアーキテクチャ](architecture.md) | ディレクトリ構成・起動から翻訳・更新までの流れ・設定などの保存 |
| [リリースと変更履歴](release.md) | 変更履歴の書き方・`release.ps1` の手順と前提・手動で残る作業・更新署名鍵 |
| [モデル (開発時)](models.md) | 固定 revision・ピンするファイル・手元で用意したモデルの扱い |
| [トラブルシューティング](troubleshooting.md) | ビルド・実行時によくある問題 |

## 開発の流れ

1. 最新の `origin/develop` から作業ブランチを切ります (名前の付け方と手順は [ブランチ](contributing.md#ブランチ) と [worktree](contributing.md#worktree))
2. 変更したら最低限 `cargo fmt`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all-targets` を通します。仕上げに `./scripts/windows/check.ps1` を実行します
3. 変更に対応する文書を同じブランチで更新します (対象は [ドキュメントの同期](contributing.md#ドキュメントの同期))。利用者に見える変更は [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` に追記します
4. コミットメッセージは `種別: 日本語の要約` にします ([コミット](contributing.md#コミット))
5. `origin` (Gitea) で `develop` 向けの PR を作ります ([Pull Request](contributing.md#pull-request))

依存を追加するときは [`deny.toml`](../../deny.toml) のライセンス方針に合うか確かめてください。`unsafe` を新たに使う場合は [Lint 方針](quality.md#lint-方針) の許可リストに加える必要があり、事前に相談してください。
