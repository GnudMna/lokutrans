# リリースと変更履歴

バージョンごとの変更内容は [CHANGELOG.md](../../CHANGELOG.md) に記載します ([Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) 形式)。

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

1. MSI / ポータブル ZIP を作る場合は、署名の準備 (`minisign` コマンド・`keys/update-signing/*.pub`・`LOKUTRANS_SIGNING_KEY`) と、同梱文書の生成に使う mdBook (固定版)・cargo-about があることを検証 (成果物を作ってから失敗しないよう、ビルド前に確認する)
2. 新しいバージョンが現在のバージョンより大きいことと、現在のブランチが `release/v{version}` であることを検証 (どちらかを満たさなければ失敗)
3. ルートの `Cargo.toml` の `[workspace.package]` の `version` を更新する (両クレートが共有する)
4. [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` 節を `## x.y.z - YYYY-MM-DD` へ移し、空の `Unreleased` を残す
5. `Cargo.lock` のパッケージ version を同期する
6. `check.ps1` で品質チェック (fmt / clippy / deny / test / doc / 画面 / Markdown / knip / pnpm audit。`-Quick` なしの全項目)
7. `cargo test --test glossary_model -- --ignored --nocapture` で実モデルによる用語集の検証 (スキップ不可。`-SkipCheck` でも実行する。モデルの用意は下の「前提」を参照)
8. `Release: v{version}` で Git コミット (`Cargo.lock` を含む)
9. `build-msi.ps1` で MSI を作成する (`dist` プロファイル。`THIRD_PARTY_NOTICES` と利用者向けドキュメントを生成して同梱する)。作成後に MSI のメタデータと同梱ファイルを検証する (`verify-msi.ps1` と同じ)
10. `build-portable.ps1` でポータブル ZIP を作成する (MSI 作成済みなら `-SkipBuild` / `-SkipNotices` で成果物を再利用)
11. 作成したアセットへ minisign で署名し (`*.minisig`)、`keys/update-signing/*.pub` で検証する ([更新署名鍵](#更新署名鍵))。アセットは Cargo の target ディレクトリ (`CARGO_TARGET_DIR` を指定したときはその値) の `wix` と `portable` から探し、作成した種別 (MSI / ポータブル ZIP) のものが無ければ失敗する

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

- MSI / ポータブル ZIP を作る場合は `minisign` をインストールし、環境変数 `LOKUTRANS_SIGNING_KEY` に秘密鍵のパスを設定しておく ([更新署名鍵](#更新署名鍵)。`-DryRun` でも検証する)
- `release/v{version}` ブランチ上で実行すること (例: `release/v1.1.0` で `-Version 1.1.0`)
- リリース前に [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` 節へ変更内容を記載しておく (空だと失敗する)
- FuguMT と quickmt の日英・英日のモデルと Hy-MT3 のモデルを、debug ビルドのデータフォルダ (`%LOCALAPPDATA%\lokutrans-dev\models`) に取得済みであること (実モデルでの用語集検証に使う。`-DryRun` では検証しない)。`cargo test` は debug ビルドのため、製品版のモデル (`%LOCALAPPDATA%\lokutrans\models`) は読まない ([開発ビルドと製品版](setup.md#開発ビルドと製品版))。debug ビルド (`cargo run`) で各モデルを選んで両方向を一度ずつ翻訳するか、製品版の `models` フォルダの中身をコピーしておく
- 既定では作業ツリーがクリーンであること (`-AllowDirty` で上書き可)
- MSI 作成には `cargo-wix` と WiX Toolset v3、MSI / ポータブル ZIP の作成には `cargo-about` と mdBook が必要 ([同梱文書](scripts.md#同梱文書))

**手動で残る作業:**

1. 利用者向けの変更があれば [docs/user/](../user/introduction.md) と [README.md](../../README.md) も合わせて更新しておく (同梱するドキュメントはリリース時の内容で作られる)
2. `release.ps1` を実行する
3. `git push -u origin release/v{version}` でリモートへ反映する
4. Gitea 上で `v{version}` タグを付与する
5. GitHub Release へ MSI (`target/wix/`) / ポータブル ZIP (`target/portable/`。`CARGO_TARGET_DIR` 指定時はその配下) と、それぞれの署名ファイル (`*.msi.minisig` / `*-portable.zip.minisig`) をアップロードする
6. GitHub Release を公開し (ドラフト・プレリリースはアプリの更新対象にならない)、次を確認する。アプリ更新は digest と署名のどちらかが欠けると適用しない
   - `https://api.github.com/repos/GnudMna/lokutrans/releases/latest` がこの版を返し、各アセットに `digest` (`sha256:<hex>`) がある
   - 署名ファイルをアセットと同じ URL 形式 (`https://github.com/GnudMna/lokutrans/releases/download/{tag}/{asset}.minisig`) で取得できる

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
