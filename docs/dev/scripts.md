# スクリプトと同梱文書

## スクリプトの一覧

| パス | 内容 |
| --- | --- |
| `scripts/windows/build.ps1` | `cargo build` (`--release` / `-r` 可。それ以外の引数はエラー) |
| `scripts/windows/check.ps1` | 品質チェック一式 (画面のビルドを含む)。`-Quick` で `origin/develop` からの変更に関係するレーンだけを実行する ([品質チェック](quality.md)) |
| `scripts/windows/format.ps1` | `cargo fmt` |
| `scripts/windows/clippy.ps1` | Clippy |
| `scripts/windows/test.ps1` | `cargo test --all-targets` と `cargo test --doc` |
| `scripts/windows/check-pre-commit.ps1` | `pre-commit` フック用の軽量チェック (`cargo fmt --check`) |
| `scripts/windows/install-hooks.ps1` | Git フック (`scripts/git/hooks/`) を有効にする。`pre-commit` が `cargo fmt --check`、`pre-push` が push 前に `check.ps1` を実行する (省略する場合は `LOKUTRANS_SKIP_HOOK=1` または `--no-verify`) |
| `scripts/windows/uninstall-hooks.ps1` | `install-hooks.ps1` で有効にした Git フックを無効にする |
| `scripts/windows/build-msi.ps1` | `dist` プロファイルでビルドし MSI を作成。作成後に `verify-msi.ps1` と同じ検証をする (`-SkipVerify` で省く) |
| `scripts/windows/verify-msi.ps1` | ビルド済み MSI のメタデータと同梱ファイルの検証 (`-MsiPath` で対象を指定、`-SkipExtract` で展開の検証を省く) |
| `scripts/windows/build-portable.ps1` | `dist` プロファイルでビルドしポータブル ZIP を作成 |
| `scripts/windows/fetch-pdfium.ps1` | 固定版の `pdfium.dll` を取得し、`{target}/debug` と `{target}/release` へ置く (開発時に PDF の翻訳を動かすため) |
| `scripts/windows/fetch-llama.ps1` | 固定版の llama.cpp (`llama-server.exe` と DLL) を取得し、`{target}/debug/llama` と `{target}/release/llama` へ置く (開発時に Hy-MT3 で翻訳するため) |
| `scripts/windows/release.ps1` | リリース手順の一括実行 (バージョン更新 / 品質チェック / MSI / ポータブル ZIP) |
| `scripts/windows/sign-release.ps1` | 作成済みの MSI / ポータブル ZIP への署名のみ ([途中で失敗した場合](release.md#途中で失敗した場合)) |
| `scripts/make-icon.py` | アプリアイコンと MSI 用ビットマップ (`assets/`) の再生成 (`uv run scripts/make-icon.py`) |

`scripts/common/` は上記スクリプトから読む共通ヘルパーです (プロジェクトルート移動、実行中のコンソールの出力の UTF-8 化 (`console-encoding.ps1`。pwsh は既定でコンソールのコードページ (CP932) で外部コマンドの出力を読むため、cargo・pnpm の日本語や Git フックの出力が化けるのを防ぐ)、外部コマンドの終了コード検証、バージョン更新、WiX 検証、MSI の検証 (`verify-msi.ps1`)、品質チェックのレーンの並列実行 (`parallel.ps1`) と変更ファイルからの絞り込み (`changed-files.ps1`)、`cargo-deny` 呼び出し、`deny.toml` と `about.toml` の許可ライセンスの一致検証、`native-notices.txt` の版の検証、画面 (`crates/lokutrans/ui/`) のビルド (cargo を呼ぶスクリプトはどれも先に行う)、更新アセットへの minisign 署名と検証、Cargo target / host triple の解決、`THIRD_PARTY_NOTICES` の生成、利用者向けドキュメントの mdBook ビルドと WiX 断片の生成、PDFium と llama.cpp の取得と検証、OpenMP ランタイム (`vcomp140.dll`) の検出と署名確認、ダブルクリック時の待機など)。`scripts/templates/` は `THIRD_PARTY_NOTICES` の雛形と、cargo-about が扱わない素材の表示です。

このページの `{target}` は Cargo の target ディレクトリです。環境変数 `CARGO_TARGET_DIR` → Cargo の設定の `build.target-dir` (親ディレクトリの `.cargo/config.toml` を含む。`cargo metadata` で読む) → プロジェクト直下の `target` の順に決めます (`scripts/common/cargo-target.ps1`)。`-SkipBuild` で再利用する成果物と、`release.ps1` が署名するアセットも同じ場所から探すため、一連の作業では `CARGO_TARGET_DIR` を同じ値にしてください。

## 配布物の作成

### MSI (`build-msi.ps1`)

出力先は `{target}/wix/lokutrans-{version}-{arch}.msi` です (そこに MSI が無ければ失敗します)。

- **ビルド:** 本体と更新プログラムは `cargo build --profile dist --locked -p lokutrans -p lokutrans-updater` で先にビルドし、`cargo wix` には `--no-build` を渡します (`cargo wix` は本体のパッケージしかビルドしないため)。既存の `{target}/dist/*.exe` から MSI だけ作る場合は `-SkipBuild` を付けます
- **WiX ソース:** [`wix/main.wxs`](../../wix/main.wxs)、日本語文字列は [`wix/ja-jp.wxl`](../../wix/ja-jp.wxl) です。バナーと Welcome / Exit 背景は `assets/wix-banner.bmp` / `assets/wix-dialog.bmp` で、`scripts/make-icon.py` から再生成できます
- **スタートメニュー:** 「Lokutrans」と「Lokutrans ドキュメント」(`docs\index.html`) を追加します

インストーラーは perUser で、既定の配置先は `%LOCALAPPDATA%\lokutrans` です。

| 配置 | 内容 |
| :--- | :--- |
| `bin\` | `lokutrans.exe`・`lokutrans-updater.exe` (更新プログラム)・`pdfium.dll`・`vcomp140.dll` |
| `bin\llama\` | Hy-MT3 の推論に使う llama.cpp |
| 直下 | `LICENSE`・`THIRD_PARTY_NOTICES` |
| `docs\` | 利用者向けドキュメント |

作成後は `scripts/common/verify-msi.ps1` が次を確かめます。

- `crates/lokutrans/Cargo.toml` の `upgrade-guid` と `wix/main.wxs` の `UpgradeCode` の一致
- MSI の ProductName・ProductVersion (ワークスペースの版)・Manufacturer・言語・UpgradeCode・perUser・Platform (x64)・Feature
- 同梱ファイル (上の表と `$LlamaRuntimeFiles`、`docs/user/SUMMARY.md` の各ページ)。利用者向けドキュメントのページを足したら、同ファイルの `$MsiRequiredDocPages` にも足してください
- 管理インストール (`msiexec /a`。インストールはしない) で一時フォルダへ展開した、実行ファイルの大きさ・PE のマシン種別 (x64)・`THIRD_PARTY_NOTICES` の見出し
- `THIRD_PARTY_NOTICES` と今回の生成物の一致 (`-CompareNotices`)。今回書き出した MSI のパスを渡す `build-msi.ps1` からだけ確かめます (単独の `verify-msi.ps1` は別時点の MSI を検証し得るため)

### ポータブル ZIP (`build-portable.ps1`)

出力先は次のとおりです。

| 種類 | パス |
| --- | --- |
| 配布フォルダ | `{target}/portable/lokutrans-{version}-{target-triple}-portable/` |
| ZIP | `{target}/portable/lokutrans-{version}-{target-triple}-portable.zip` |

同梱内容は `lokutrans.exe` / `lokutrans-updater.exe` (更新プログラム) / `pdfium.dll` / `vcomp140.dll` / `llama\` (llama.cpp) / `portable` マーカー / `LICENSE` / `THIRD_PARTY_NOTICES` / `PORTABLE.txt` / `docs\` (利用者向けドキュメント) です。モデルは同梱しません。既存の `{target}/dist/lokutrans.exe` と `lokutrans-updater.exe` を使う場合は `-SkipBuild`、フォルダのみ作る場合は `-SkipZip`、生成済みの `THIRD_PARTY_NOTICES` を使う場合は `-SkipNotices` を付けます。再実行時に既存フォルダ内の `lokutrans.exe` が起動中だと置き換えに失敗します。トレイから終了してから再実行してください。

## Python スクリプトの依存

`scripts/make-icon.py` は [uv](https://docs.astral.sh/uv/) で実行します。依存はスクリプト冒頭の [PEP 723](https://peps.python.org/pep-0723/) メタデータ (`# /// script` ブロック) に書き、requirements ファイルや仮想環境の手作業の用意は要りません。

| 項目 | 内容 |
| :--- | :--- |
| 直接依存 | `==` で版を固定する |
| 間接依存 | `[tool.uv]` の `exclude-newer` で、解決に使う公開日の上限を固定する。上限を動かすと間接依存も更新される |
| Python | `requires-python` の範囲で uv が用意する |
| 更新 | 版と `exclude-newer` を同時に書き換え、`assets/` に差分が出ないことを確かめる |

`make-icon.py` は固定した Pillow で、コミット済みの `assets/` と同一のバイト列を出力します。

## 同梱文書

MSI とポータブル ZIP には、`LICENSE`・`THIRD_PARTY_NOTICES`・利用者向けドキュメント (`docs\`) を同梱します。`build-msi.ps1` と `build-portable.ps1` が作成のたびに生成します。

| 項目 | 内容 |
| --- | --- |
| `THIRD_PARTY_NOTICES` | `scripts/common/generate-third-party-notices.ps1` が [cargo-about](https://github.com/EmbarkStudios/cargo-about) で生成する (設定 [`about.toml`](../../about.toml)、雛形 `scripts/templates/third-party-notices.hbs`)。cargo-about が扱わない C / C++ ライブラリ (`native-notices.txt`)・PDFium (`pdfium-notices.txt` と取得したアーカイブのライセンス)・mdBook の素材 (`user-docs-notices.txt`) の表示を末尾に追記する。プロジェクトルートに出力し、Git では管理しない |
| 利用者向けドキュメントの原稿 | `docs/user/` (設定 [`book.toml`](../user/book.toml)、目次 [`SUMMARY.md`](../user/SUMMARY.md)、表紙 `introduction.md`) |
| 生成 | `scripts/common/build-user-docs.ps1`。出力は `target/user-docs/` (`CARGO_TARGET_DIR` に依らずプロジェクト直下) |
| mdBook の版 | `build-user-docs.ps1` の `$UserDocsMdBookVersion` に固定し、異なる版では失敗する (0.5 以降は静的ファイル名にハッシュが付き、版で出力が変わるため)。版の指定はこの定数だけに置き、他の文書には書かない |
| 変更履歴ページ | 原稿を `target/user-docs-src/` へ複製し、`changelog.md` を `CHANGELOG.md` の内容で置き換えてからビルドする。最初のバージョン見出しより前 (形式の説明と書き方への案内。開発者向け) は除く。`docs/user/...` へのリンクは本のページへ書き換え、本に含めない相対リンクはリンクを外す。箇条書きは「。」の位置で折り返す |
| リンク検証 | 出力 HTML の相対リンクについて、リンク先ファイルとアンカーが存在しなければ失敗する |
| MSI への収録 | ファイル名が版で変わるため、出力から WiX 断片 `{target}/wix/user-docs.wxs` (ComponentGroup `UserDocs`) を生成し、`cargo wix` に `-I` で渡す。perUser 構成のため、ディレクトリごとに HKCU の値を KeyPath とする Component を作る |

執筆中のプレビューは `mdbook serve docs/user --open` で行えます。このとき変更履歴ページは `CHANGELOG.md` をそのまま取り込むため、ページ内の相対リンクは辿れません (配布物では書き換わります)。

利用者に見える挙動を変えたら、`docs/user/` の該当ページも直してください。`crates/lokutrans/src/engine/models/spec.rs` の固定 revision を変えたときは [`docs/user/models.md`](../user/models.md) の表も合わせます。

### PDFium (`pdfium.dll`)

PDF の翻訳は [pdfium-render](https://crates.io/crates/pdfium-render) から `pdfium.dll` を動的に読み込みます。`pdfium.dll` は [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) の固定版を同梱します。

| 項目 | 内容 |
| :--- | :--- |
| 取得 | `scripts/common/pdfium.ps1` の `Get-PdfiumPackage`。target triple ごとのアーカイブを SHA-256 で検証し、`{target}/pdfium/{triple}/` へ展開する。検証済みのアーカイブがあれば取得し直さない |
| 版 | `pdfium.ps1` の `$PdfiumRelease` とルートの `Cargo.toml` (`[workspace.dependencies]`) の pdfium-render の feature (`pdfium_8179`) をそろえる。版を上げるときは SHA-256 と `scripts/templates/pdfium-notices.txt` の版の記載も変える (記載が無いと `THIRD_PARTY_NOTICES` の生成で止まる) |
| 同梱 | MSI は [`wix/main.wxs`](../../wix/main.wxs) の Component `Pdfium` (`$(var.CargoTargetDir)\pdfium\$(var.TargetTriple)\bin\pdfium.dll`)。ポータブル ZIP は `build-portable.ps1` が実行ファイルの隣へコピーする |
| ライセンス | `THIRD_PARTY_NOTICES` の 3 節。見出しと説明は `pdfium-notices.txt`、本文はアーカイブの `LICENSE` と `licenses/` を転記する |
| 開発時 | `fetch-pdfium.ps1` で `target/debug` / `target/release` に置く。デバッグビルドは環境変数 `LOKUTRANS_PDFIUM` に DLL のパスを入れても読める |

### llama.cpp (`llama\`)

翻訳モデル Hy-MT3 は、[llama.cpp](https://github.com/ggml-org/llama.cpp) の `llama-server.exe` を子プロセスで起動して推論します。CTranslate2 と同じプロセスへ別の OpenMP (`libomp.dll`) と ggml を読み込まないよう、プロセスとフォルダ (実行ファイルの隣の `llama\`) を分けています。

| 項目 | 内容 |
| :--- | :--- |
| 取得 | `scripts/common/llama.ps1` の `Get-LlamaPackage`。CPU 版の Windows x64 配布物を SHA-256 で検証し、同梱するファイル (`$LlamaRuntimeFiles`) とライセンスだけを `{target}/llama/{triple}/` へ置く。配布物に無い llama.cpp 本体のライセンスは、同じ版のソースから SHA-256 を検証して取る |
| 版 | `llama.ps1` の `$LlamaRelease`。版を上げるときはアーカイブとライセンスの SHA-256、`scripts/templates/llama-notices.txt` の版の記載、[`wix/main.wxs`](../../wix/main.wxs) の Component `Llama` も変える |
| 同梱 | MSI は `wix/main.wxs` の Component `Llama` (`bin\llama\`)。ファイルの一覧が `$LlamaRuntimeFiles` と違うと `build-msi.ps1` が止まる。ポータブル ZIP は `build-portable.ps1` が `llama\` へコピーする |
| ライセンス | `THIRD_PARTY_NOTICES` の 4 節。見出しと説明は `llama-notices.txt`、本文は `licenses/` を転記する |
| 開発時 | `fetch-llama.ps1` で `target/debug/llama` / `target/release/llama` に置く。デバッグビルドは環境変数 `LOKUTRANS_LLAMA` に `llama-server.exe` のパスを入れても読める (`glossary_model` のように実行ファイルが別のフォルダにあるテスト向け) |

### OpenMP ランタイム (`vcomp140.dll`)

CTranslate2 と oneDNN は MSVC の OpenMP でビルドするため、`lokutrans.exe` は起動時に `vcomp140.dll` を読み込みます。Visual C++ 再頒布可能パッケージが入っていない PC でも起動できるよう、実行ファイルの隣に同梱します。

| 項目 | 内容 |
| :--- | :--- |
| 取得 | `scripts/common/vc-openmp.ps1` の `Get-VcOpenMpRuntime`。vswhere で Visual Studio を探し、最新の `VC\Redist\MSVC\{版}\x64\Microsoft.VC*.OpenMP\vcomp140.dll` を使う。Microsoft の署名が有効でなければ止める |
| 同梱 | MSI は `build-msi.ps1` が `{target}\vcredist\` へコピーし、[`wix/main.wxs`](../../wix/main.wxs) の Component `VcOpenMp` が取り込む。ポータブル ZIP は `build-portable.ps1` が実行ファイルの隣へコピーする |
| ライセンス | Visual Studio の再頒布可能ファイル。`THIRD_PARTY_NOTICES` の 2 節の冒頭に同梱していることを書く (`native-notices.txt`) |

### 同梱する第三者素材とライセンス

cargo-about は Rust の依存 (クレート) だけを扱います。それ以外の素材の表示は `scripts/templates/` に手で書き、`THIRD_PARTY_NOTICES` の末尾に追記します。

| 素材 | 表示 | 扱い |
| --- | --- | --- |
| CTranslate2 とともに組み込まれる C / C++ ライブラリ (CTranslate2・cpu_features・spdlog・{fmt}・BS::thread_pool・数学関数ヘッダ) | `native-notices.txt` | `ct2rs-sys` に同梱されたソースからビルドされ、実行ファイルに組み込まれる。ライセンス本文は同梱ソースから転記した |
| oneDNN とその同梱ライブラリ (Xbyak・Instrumentation and Tracing Technology API・spdlog・Boost の一部) | `native-notices.txt` | `onednn-src` に同梱されたソースからビルドされる。x64 の CPU 向けに組み込まれるものだけを、同梱の `THIRD-PARTY-PROGRAMS` から転記した (GPU・ARM・RISC-V 向けとテスト用は組み込まれない) |
| SentencePiece とその同梱ライブラリ (Abseil・Protocol Buffers lite・Darts-clone・esaxx) | `native-notices.txt` | `sentencepiece-sys` に同梱されたソースからビルドされる |
| mdBook のテーマ (ページの雛形・`book.js`・`toc.js`・CSS・favicon) | `user-docs-notices.txt` | MPL-2.0。改変せずに同梱し、ライセンス全文とソースの入手先を表示する |
| highlight.js / clipboard.js / Font Awesome Free のアイコン | `user-docs-notices.txt` | BSD-3-Clause / MIT / CC BY 4.0 |
| PDFium と同梱ライブラリ (FreeType・libjpeg-turbo・libpng・zlib・OpenJPEG・lcms・ICU・Abseil など) | `pdfium-notices.txt` + アーカイブのライセンス | `pdfium.dll` として改変せずに同梱する。FreeType は FTL と GPLv2 の二重ライセンスで、FTL を選ぶ |
| llama.cpp・ggml・nlohmann/json・Wuffs・cpp-httplib・BoringSSL・xxHash・rotate-bits・llamafile の sgemm・YaRN・LLVM OpenMP (`libomp.dll`) | `llama-notices.txt` + 配布物とソースのライセンス | Wuffs は MIT OR Apache-2.0、BoringSSL は Apache-2.0、xxHash は BSD-2-Clause、LLVM OpenMP は Apache-2.0 WITH LLVM-exception、ほかは MIT。`llama\` に改変せずに同梱する |
| Open Sans / Source Code Pro (mdBook 既定の Web フォント) | なし | 同梱しない。[`docs/user/theme/fonts/fonts.css`](../user/theme/fonts/fonts.css) を空にして外している |

- **版の検証:** `check.ps1` と `generate-third-party-notices.ps1` は、`Cargo.lock` の `ct2rs-sys` / `sentencepiece-sys` / `onednn-src` の版が `native-notices.txt` に書かれていなければ失敗します (`scripts/common/check-native-notices.ps1`)。これらの版を上げたら、組み込まれるライブラリ (ビルド時の CMake 設定) とライセンスを確認して表示を更新してください。`build-user-docs.ps1` は、出力にフォントが含まれないことと、mdBook・highlight.js・clipboard.js・Font Awesome の版が `user-docs-notices.txt` に書かれていることを確かめます
- **MPL-2.0 の扱い:** `deny.toml` の方針では MPL を許可しませんが、これは Rust の依存クレートに対するものです。mdBook のテーマはリンクしない別ファイルで、改変せずにソースのまま配るため、ファイル単位の義務 (ライセンス全文とソースの入手先の表示) を満たせば本体のライセンスに影響しません。テーマのファイルを改変 (`docs/user/theme/` で上書き) すると、改変したファイルも MPL-2.0 で提供する必要があるため、フォントの無効化 (空の `fonts.css`) 以外の上書きは避けてください
