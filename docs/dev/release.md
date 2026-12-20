# リリースと変更履歴

バージョンごとの変更内容は [CHANGELOG.md](../../CHANGELOG.md) に記載します ([Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) 形式)。

## 変更履歴の書き方

[CHANGELOG.md](../../CHANGELOG.md) は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) の形式に従い、バージョン番号は [Semantic Versioning](https://semver.org/lang/ja/) に準拠します。作業中の変更は `## Unreleased` 節に追記し (スキル `/changelog`)、リリース時に `release.ps1` がバージョン節へ移します。`release.ps1` が `Unreleased` 節を読むため、見出しの構造を崩さないでください。既存のバージョン節は編集しません。

各リリースは次の節で分類します (該当が無い節は省略します)。節はこの表の順に並べます。

| 節 | 内容 |
| :--- | :--- |
| **Added** | 新機能 |
| **Changed** | 既存機能の変更 |
| **Fixed** | 不具合修正 |
| **Security** | 脆弱性・防御の強化 |
| **Removed** | 削除した機能 |

項目は次のとおり書きます。

- 利用者に影響する変更だけを書きます。テスト・リファクタリング・開発用スクリプト・開発者向けドキュメント・依存更新など、利用者から見えない変更は書きません (セキュリティ修正の依存更新は除きます)
- 1 項目 1 文で、100 字程度までにします。補足は入れ子の箇条書きにします
- 文末は「〜した」とせず、「〜を追加」「〜を修正」のように体言止めにします (動詞は「〜する」の形)
- 利用者から見た症状と、変更後の挙動を書きます。原因や内部実装の説明は書きません
- 識別子・キー名・ファイル名の列挙は避け、必要なものだけ書きます

`CHANGELOG.md` は MSI / ポータブル ZIP に同梱する変更履歴ページにもなります。同梱ページでは最初のバージョン見出しより前を除いて表示し、複数の文がある項目を「。」で折り返します ([同梱文書](scripts.md#同梱文書))。

## リリーススクリプト (`release.ps1`)

`scripts/windows/release.ps1` で、バージョン更新から MSI / ポータブル ZIP 作成までを一括実行できます。

```powershell
# origin/develop を最新化してからリリースブランチを作成 (バージョンとブランチ名が一致必須)
git fetch origin develop
git switch -c release/v1.1.0 origin/develop

# 明示的なバージョン指定
./scripts/windows/release.ps1 -Version 1.1.0

# 最初のリリース (Cargo.toml の 0.0.0 -> 1.0.0)。release/v1.0.0 ブランチで実行する
./scripts/windows/release.ps1 -Version 1.0.0

# マイナーリリース (1.0.0 -> 1.1.0)。事前に release/v1.1.0 ブランチへ切り替えておくこと
./scripts/windows/release.ps1 -Bump Minor

# 変更内容の確認のみ (ファイル・Git・MSI・ポータブル ZIP は触らない)
./scripts/windows/release.ps1 -Version 1.1.0 -DryRun
```

**自動で行うこと:**

1. MSI / ポータブル ZIP を作る場合は、署名の準備 (`minisign` コマンド・`keys/update-signing/*.pub`・`LOKUTRANS_SIGNING_KEY`) と、同梱文書の生成に使う mdBook (固定版)・cargo-about があることを検証します (成果物を作ってから失敗しないよう、ビルド前に確認する)
2. 新しいバージョンが現在のバージョンより大きいことと、現在のブランチが `release/v{version}` であることを検証します (どちらかを満たさなければ失敗。[再開](#途中で失敗した場合)の場合は同じバージョンも受け付ける)
3. [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` 節を `## x.y.z - YYYY-MM-DD` へ移し、空の `Unreleased` を残します
4. ルートの `Cargo.toml` の `[workspace.package]` の `version` を更新します (両クレートが共有する)
5. `Cargo.lock` のパッケージ version を同期します
6. `check.ps1` で品質チェックをします (fmt / clippy / deny / test / doc / 画面 / Markdown / knip / pnpm audit。`-Quick` なしの全項目)
7. `cargo test --test glossary_model -- --ignored --nocapture` で、実モデルで用語集を検証します (スキップ不可。`-SkipCheck` でも実行する。モデルの用意は下の「前提」を参照)
8. `Release: v{version}` で Git にコミットします (`Cargo.lock` を含む)
9. `build-msi.ps1` で MSI を作成します (`dist` プロファイル。`THIRD_PARTY_NOTICES` と利用者向けドキュメントを生成して同梱する)。作成後に MSI のメタデータと同梱ファイルを検証します (`verify-msi.ps1` と同じ)
10. `build-portable.ps1` でポータブル ZIP を作成します (MSI 作成済みなら `-SkipBuild` / `-SkipNotices` で成果物を再利用)
11. 作成したアセットへ minisign で署名し (`*.minisig`)、`keys/update-signing/*.pub` で検証します ([更新署名鍵](#更新署名鍵))。アセットは Cargo の target ディレクトリ (`CARGO_TARGET_DIR` を指定したときはその値) の `wix` と `portable` から探し、作成した種別 (MSI / ポータブル ZIP) のものが無ければ失敗します

**主なオプション:**

| オプション | 説明 |
| --- | --- |
| `-Bump Patch\|Minor\|Major` | 現在のバージョンから SemVer インクリメント |
| `-Version x.y.z` | 新バージョンを明示指定 (`-Bump` と排他) |
| `-Date yyyy-MM-dd` | リリース日 (既定: 本日) |
| `-DryRun` | 更新予定を表示するのみ |
| `-SkipCheck` | 品質チェックをスキップ |
| `-SkipMsi` | MSI 作成をスキップ |
| `-SkipPortable` | ポータブル ZIP 作成をスキップ |
| `-NoCommit` | Git コミットをスキップ |
| `-AllowDirty` | 未コミット変更があっても続行 |

**前提:**

- MSI / ポータブル ZIP を作る場合は `minisign` をインストールし、環境変数 `LOKUTRANS_SIGNING_KEY` に秘密鍵のパスを設定しておきます ([更新署名鍵](#更新署名鍵)。`-DryRun` でも検証する)
- `release/v{version}` ブランチ上で実行します (例: `release/v1.1.0` で `-Version 1.1.0`)
- リリース前に [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` 節へ変更内容を記載しておきます (空だと失敗する)
- FuguMT と quickmt の日英・英日のモデルと Hy-MT3 のモデルを、debug ビルドのデータフォルダ (`%LOCALAPPDATA%\lokutrans-dev\models`) に取得済みであることが必要です (実モデルでの用語集検証に使う。`-DryRun` では検証しない)。`cargo test` は debug ビルドのため、製品版のモデル (`%LOCALAPPDATA%\lokutrans\models`) は読みません ([開発ビルドと製品版](setup.md#開発ビルドと製品版))。debug ビルド (`cargo run`) で各モデルを選んで両方向を一度ずつ翻訳するか、製品版の `models` フォルダの中身をコピーしておきます
- 既定では作業ツリーがクリーンであることが必要です (`-AllowDirty` で上書き可)
- MSI 作成には `cargo-wix` と WiX Toolset v3、MSI / ポータブル ZIP の作成には `cargo-about` と mdBook が必要です ([同梱文書](scripts.md#同梱文書))

### 途中で失敗した場合

原因を直し、同じブランチで同じ `-Version` を指定して `release.ps1` を再実行します。`CHANGELOG.md` に `## x.y.z - YYYY-MM-DD` の節があれば再開とみなし、次のように進めます。

- 続行するかを確認します (`y` 以外は中止)。完了済みのリリースを再実行した場合も再開とみなすため、そのときは中止してください

- 更新済みの `CHANGELOG.md` と `Cargo.toml` は書き換えません (リリース日は最初の実行のまま)
- `Cargo.toml`・`Cargo.lock`・`CHANGELOG.md` の未コミット変更は許可します。ほかの変更は先にコミットします
- `Release: v{version}` のコミット後に失敗していた場合、コミットは作り直しません
- 品質チェック以降はすべて実行し直します

修正の変更履歴は `Unreleased` 節ではなく、そのバージョンの節へ書きます (`Unreleased` に項目があると再開できません)。`-Bump` は現在のバージョンから数えるため、再開には使えません。

MSI とポータブル ZIP の作成が成功し、署名だけが失敗した場合 (パスワードの入力誤りなど) は、署名のみやり直せます。

```powershell
./scripts/windows/sign-release.ps1
```

`Cargo.toml` のバージョンのアセットへ署名します。MSI は署名前に `verify-msi.ps1` と同じ検証をします。作成していない種別は `-SkipMsi` / `-SkipPortable` で除きます。ビルドが失敗した場合は、同じバージョンの古いアセットが残っていることがあるため、`release.ps1` を再実行してください。

**手動で残る作業:**

1. 利用者向けの変更があれば [docs/user/](../user/introduction.md) と [README.md](../../README.md) も合わせて更新しておきます (同梱するドキュメントはリリース時の内容で作られる)
2. `release.ps1` を実行します
3. `git push -u origin release/v{version}` でリモートへ反映します
4. Gitea 上で `v{version}` タグを付与します
5. GitHub Release へ MSI (`target/wix/`) / ポータブル ZIP (`target/portable/`。`CARGO_TARGET_DIR` 指定時はその配下) と、それぞれの署名ファイル (`*.msi.minisig` / `*-portable.zip.minisig`) をアップロードします
6. GitHub Release を公開し (ドラフト・プレリリースはアプリの更新対象にならない)、次を確認します。アプリ更新は digest と署名のどちらかが欠けると適用しません
   - `https://api.github.com/repos/GnudMna/lokutrans/releases/latest` がこの版を返し、各アセットに `digest` (`sha256:<hex>`) があります
   - 署名ファイルをアセットと同じ URL 形式 (`https://github.com/GnudMna/lokutrans/releases/download/{tag}/{asset}.minisig`) で取得できます

アプリ側の更新処理 (GitHub からのダウンロード、サイズ上限・SHA-256・署名の検証、ポータブル差し替え) は [アーキテクチャの「更新」](architecture.md#更新) を参照してください。

## 更新署名鍵

アプリ更新のアセットは minisign (Ed25519) で署名します。公開鍵は `keys/update-signing/*.pub` に置き、`crates/lokutrans-updater/build.rs` がビルド時にすべて埋め込みます。秘密鍵はリポジトリに置きません。公開鍵が 1 つも無いビルドは更新を適用できません。

```powershell
# minisign の導入
winget install jedisct1.minisign

# 鍵ペアの生成 (秘密鍵はリポジトリ外へ。パスワード保護を推奨)
minisign -G -p keys/update-signing/lokutrans-release-key.pub -s "$env:USERPROFILE\.minisign\lokutrans-release.key"

# release.ps1 が使う秘密鍵のパス
$env:LOKUTRANS_SIGNING_KEY = "$env:USERPROFILE\.minisign\lokutrans-release.key"
```

`release.ps1` は各アセットに信頼コメント `lokutrans-update version={version} file={アセット名}` 付きで署名し、`keys/update-signing/*.pub` で検証してから終わります。アプリは署名の鍵と内容に加え、信頼コメントのバージョン・アセット名が更新先と一致することを確認します (古い版の正規アセットへのすり替え対策)。

鍵を入れ替えるときは、新しい公開鍵を `keys/update-signing/` へ追加した版を旧鍵で署名して配り、その版が行き渡ってから旧公開鍵を外します。秘密鍵を失うと、その鍵だけを埋め込んだ版は以後の更新を自動適用できません (手動インストールが必要)。
