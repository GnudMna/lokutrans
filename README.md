<p align="center">
  <img src="assets/icon.png" alt="Lokutrans" width="144" height="144">
</p>

<h1 align="center">Lokutrans</h1>

<p align="center">
  <strong>FuguMT / quickmt / Hy-MT3 を使う、完全ローカルの翻訳アプリ</strong><br>
  タスクトレイに常駐し、ショートカットまたはウィンドウから日英・英日に翻訳します
</p>

<p align="center">
  <a href="https://github.com/GnudMna/lokutrans/releases/latest"><img src="https://img.shields.io/github/v/release/GnudMna/lokutrans?style=flat-square&label=release&color=117A8B" alt="Release: latest"></a>
  <img src="https://img.shields.io/badge/platform-Windows_10%2B_(x64)-0078D4?style=flat-square" alt="Platform: Windows 10+ (x64)">
  <img src="https://img.shields.io/badge/inference-CPU_only-1A7F37?style=flat-square" alt="Inference: CPU only">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-9A6700?style=flat-square" alt="License: MIT"></a>
</p>

<div align="center">

推論は CPU だけで行い、翻訳するテキストやファイルを外部へ送りません。現時点では **Windows 専用** です。

<table align="center">
  <tr>
    <th align="center">🔒 完全ローカル</th>
    <th align="center">🖥️ トレイ常駐</th>
    <th align="center">⌨️ クリップボード翻訳</th>
    <th align="center">📦 ポータブル</th>
  </tr>
  <tr>
    <td align="center">オフライン推論</td>
    <td align="center">閉じても終了しない</td>
    <td align="center"><kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd></td>
    <td align="center">USB へ持ち出し可</td>
  </tr>
</table>

</div>

## できること

- **テキストの翻訳** — 入力欄の文章を <kbd>Ctrl</kbd>+<kbd>Enter</kbd> で訳します。方向は自動判定か固定です (Hy-MT3 なら 30 言語から選べます)
- **クリップボード翻訳** — <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd> でコピーした文章を訳し、クリップボードへ戻します
- **ファイルの翻訳** — PDF・テキスト・Markdown・字幕・HTML・Word を、レイアウトや書式を残したまま訳して保存します。複数のファイルをまとめて訳せ、中断しても続きから再開できます
- **改行や URL の保持** — 改行・字下げ・箇条書きの記号と、URL・メールアドレスを原文のまま残して訳します
- **用語集** — 固有名詞などを指定訳に固定します (最大 200 件)
- **履歴** — 既定 OFF。ON にすると成功した翻訳を最大 80 件、暗号化して残します
- **アプリ内更新** — 署名と SHA-256 を検証してから適用します。インストーラーの操作は要りません

詳しくは [使い方](docs/user/usage.md) と [ファイルの翻訳](docs/user/files.md) を参照してください。

## 翻訳モデル

設定で選べます。モデルはアプリに同梱せず、初めてその方向を訳すときに Hugging Face から取得します。取得後の推論はオフラインです。

| モデル | 特徴 | 取得する容量 | ライセンス |
| :--- | :--- | :--- | :--- |
| FuguMT (既定) | 軽く、メモリが少ない | 英日約 120 MB、日英約 230 MB | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| quickmt | FuguMT より訳が正確。メモリが多い | 各方向約 390 MB | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| Hy-MT3 | 訳抜けと誤訳が最も少なく、30 言語を訳せる。遅い | 両方向で共通の約 1.3 GB | [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) |

詳しくは [翻訳モデル](docs/user/models.md) を参照してください。

## インストール

| 形態 | 入手・配置 |
| :--- | :--- |
| **MSI** | ユーザー単位で `%LOCALAPPDATA%\lokutrans` へインストールします (管理者権限は不要)。スタートメニューに **Lokutrans** と **Lokutrans ドキュメント** が追加されます |
| **ポータブル ZIP** | 展開して `lokutrans.exe` を起動します。設定・モデル・ログは実行ファイルの隣の `data\` に保存されます |

起動から最初の翻訳までは [はじめて使う](docs/user/introduction.md#はじめて使う) を参照してください。

## ドキュメント

利用者向けの説明は MSI とポータブル ZIP にも HTML で同梱しています (ポータブル版は `docs\index.html`)。

| ページ | 内容 |
| :--- | :--- |
| [使い方](docs/user/usage.md) | 翻訳ウィンドウ・クリップボード翻訳・訳し方・用語集・履歴・設定・更新・ショートカット |
| [ファイルの翻訳](docs/user/files.md) | 対応形式・出力形式・保存先・形式ごとの訳すもの / 残すもの |
| [データの場所](docs/user/data.md) | 設定・履歴・モデルなどの保存先、ポータブル版、ファイルが壊れたとき |
| [翻訳モデル](docs/user/models.md) | モデルの選択・訳せる言語・取得・メモリと速度・固定版と再取得 |
| [プライバシーと更新](docs/user/privacy.md) | 通信先・履歴と通知の扱い・更新の検証 |
| [トラブルシューティング](docs/user/troubleshooting.md) | 症状別の確認事項 |
| [変更履歴](CHANGELOG.md) | バージョンごとの変更内容 |
| [開発ガイド](docs/dev/README.md) | ビルド・品質チェック・構成・リリース (開発者向け) |

## ソースからビルド

<p>
  <img src="https://img.shields.io/badge/toolchain-Rust_1.100-B7410E?style=flat-square&logo=rust&logoColor=white" alt="Toolchain: Rust 1.100">
  <img src="https://img.shields.io/badge/compiler-MSVC_(C%2B%2B)-5C2D91?style=flat-square" alt="Compiler: MSVC (C++)">
  <img src="https://img.shields.io/badge/build-CMake-064F8C?style=flat-square&logo=cmake&logoColor=white" alt="Build: CMake">
  <img src="https://img.shields.io/badge/frontend-Node.js_26%2B-417E38?style=flat-square&logo=nodedotjs&logoColor=white" alt="Frontend: Node.js 26+">
</p>

Rust 1.100、Visual Studio の C++ ビルドツール、CMake、Node.js 26 以降と pnpm (画面のビルド) が必要です。

```powershell
cd crates/lokutrans/ui; pnpm install --frozen-lockfile; pnpm run build; cd ../../..
cargo build --release
```

初回は CTranslate2 などをソースから組むため時間がかかります。PDF の翻訳と Hy-MT3 の実行に要るファイルの用意、品質チェック、MSI の作成は [開発ガイド](docs/dev/README.md) を、パスが長すぎて失敗するときは [パスが長すぎるとき](docs/dev/setup.md#パスが長すぎるとき) を参照してください。

## ライセンス

アプリ本体は [MIT License](LICENSE) で提供します。配布物には第三者ソフトウェアのライセンス表示 (`THIRD_PARTY_NOTICES`) を同梱しています。翻訳モデルは同梱しないため、利用時は各モデルのライセンス ([翻訳モデル](#翻訳モデル) の表) に従ってください。
