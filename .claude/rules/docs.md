---
paths:
  - "docs/**/*.md"
  - "README.md"
  - "CHANGELOG.md"
  - "keys/**/*.md"
  - "CLAUDE.md"
  - ".claude/rules/*.md"
  - ".claude/skills/**/*.md"
---

# ドキュメント規約

同じ説明は 1 か所にだけ書き、ほかの文書からはリンクで参照する。置き場所は次のとおり。

| 文書 | 読み手 | 書くこと |
| :--- | :--- | :--- |
| `README.md` | 利用者・初見の開発者 | 概要と各文書への入口 |
| `docs/user/` | 利用者 | 使い方・データの場所・プライバシー・モデル・トラブルシューティング |
| `docs/dev/` | 開発者 | 前提環境・ビルド・品質チェック・スクリプト・ディレクトリ構成・アーキテクチャ・リリース (入口は `docs/dev/README.md`) |
| `CHANGELOG.md` | 利用者 | 利用者に影響する変更 |
| `CLAUDE.md` / `.claude/` | Claude Code | 作業時に間違えやすい点・規約・手順。`docs/dev/` の内容は複製せずリンクする |

## 文体

文書によって文体が異なる。既存の文体に合わせ、混在させない。

| 文書 | 文体 |
| :--- | :--- |
| `README.md` / `docs/user/` / `docs/dev/` | です・ます調 |
| `CHANGELOG.md` の項目 | 体言止め (書き方は `docs/dev/release.md` の「変更履歴の書き方」に従う) |
| `CLAUDE.md` / `.claude/` / `keys/**/*.md` / `CHANGELOG.md` の冒頭 (最初の見出しより前の説明) | 常体 (だ・である調) |

- 括弧・コロンは半角を使う
- 新しく作る表の区切りは `| :--- | :--- |` の形式にする。既存の表は、その文書の形式に合わせる

## 文書ごとの規約

- `docs/user/` (mdBook 原稿): MSI / ポータブル ZIP に HTML で同梱するため、`docs/dev/` やソースなど本に含まれないファイルへリンクしない。`build-user-docs.ps1` がリンク切れを検出する。ページを足したら `SUMMARY.md` の目次にも加える。`docs/user/theme/` はフォント無効化 (`fonts.css`) 以外を上書きしない (MPL-2.0 の扱いは `docs/dev/scripts.md` の「同梱する第三者素材とライセンス」)
- `docs/user/changelog.md`: ビルド時に `CHANGELOG.md` で置き換わるため直接編集しない
- `docs/dev/` (通常の Markdown。配布物には同梱しない): リポジトリのファイルへは `../../` から始まる相対リンクで張る。ページを足したら `docs/dev/README.md` の目次にも加える。ディレクトリ構成 (`architecture.md`) は実際の配置と一致させ、ファイルを足した・消したら同じ変更で直す (構成図・本文のパス・相対リンクの実在は `cargo test --test flow architecture_doc::` が検出する)
- `CHANGELOG.md`: 書き方は `docs/dev/release.md` の「変更履歴の書き方」に従う (スキル `/changelog`)。冒頭には形式の説明と書き方への案内だけを置き、規約を書き足さない。`release.ps1` が `Unreleased` 節を読むため、見出し構造を崩さない。既存のバージョン節は編集しない
- mdBook の版は `build-user-docs.ps1` の `$UserDocsMdBookVersion` にだけ書き、他の文書に書かない
