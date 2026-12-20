# 構成とアーキテクチャ

## ディレクトリ構成

```text
crates/
  lokutrans/           本体
    Cargo.toml         本体のパッケージ (依存は `workspace = true` で参照。MSI の設定 `[package.metadata.wix]`)
    build.rs           Windows リソース・画面 (`ui/dist`) の埋め込み・画面のソースが `ui/dist` より新しい場合と静的 CRT が外れた場合の警告
    src/
      main.rs          バイナリ。単一インスタンス、ログ、UI の起動
      lib.rs           ライブラリ。設定・パス・ログ・ホットキー・自動起動
                       ・同梱文書・用語集・履歴・エンジンの公開 API (`persist` は非公開)。
                       更新は `crates/lokutrans-updater` を `update` として再公開する
      config.rs        config.toml (表示・起動・通知・beam 幅・履歴のプライバシー・ホットキー・ファイル翻訳・docx の展開上限・ウィンドウ位置。範囲と壊れたときの扱いは「ポータブルと保存」)
      glossary.rs      用語集の読み書きと翻訳前後の退避 / 戻し (最大 200 件)
      history.rs       翻訳履歴 (最大 80 件。記録ごとに DPAPI で暗号化した追記形式で保存)
      history/
        entry.rs       履歴 1 件の画面向けの表示 (照合キー・経過表示・プレビュー)
        log.rs         書き込みスレッドへ渡す変更 (`HistoryChange`) と、追記・書き直しを使い分ける書き込み先 (`HistoryLog`)
        storage.rs     履歴ファイルの読み込み (記録の復号と再生、追記できるかの判定)
      persist/         原子的差し替え・壊れた TOML の退避・記録ごとに暗号化する追記形式 (`sealed_log`。履歴と途中経過が使う) (クレート非公開)
        mod.rs         一時ファイル + `fs::rename` による原子的差し替え
        dpapi.rs       DPAPI による暗号化・復号
        toml.rs        読み書き (暗号化版を含む)・破損回復・ポータブル初回コピー
        sealed_log.rs  記録ごとに DPAPI で暗号化した「長さ + 暗号文」の並びの追記と読み込み (末尾が欠けても手前までは読む)
      autostart.rs     Windows ログイン時起動 (`Run` キー)
      documents.rs     同梱文書 (docs / LICENSE / THIRD_PARTY_NOTICES) の場所の解決と表示 (MSI は `bin` の一つ上、ポータブルは exe 隣)、訳したファイルを開く / エクスプローラーで表示、https のページをブラウザで開く
      hotkey.rs        グローバルホットキーの設定表現
      logging.rs       ログのサイズ上限と世代ローテーション、panic の記録
      paths.rs         通常インストール / ポータブルの配置 (debug ビルドは lokutrans-dev に分離)
      num.rs           数値変換の補助 (`as f32` の `cast_precision_loss` 許可をここだけに置く)
      error.rs         クレート共通エラー (設定・モデル・翻訳など種類ごとに分岐)
      test_support.rs  ユニットテスト共通の一時ディレクトリ (テスト時のみ)
      desktop/         デスクトップ統合 (画面に依存せず、起床は呼び出し側のコールバックで受ける)
        tray.rs        トレイアイコンとメニュー (選択・有効状態・項目の出し入れは `TrayState` からまとめて揃える)
        foreground.rs  キー入力を偽装しないウィンドウの前面化 (`SetForegroundWindow`)
        file.rs        ファイル翻訳 (PDF・テキスト・Markdown・字幕・HTML・Word) の型と進行状態 (ファイルごとの結果)
          inputs.rs    ファイルの選択 (複数可)・保存先のフォルダ・保存するパスの計画
          job.rs       別スレッドでの順次実行・取り消し・進み具合と結果の反映・終了時の確認
          labels.rs    選択肢の説明・対応形式の案内・一覧の状況・結果の一言と注意の文言
        update.rs      更新確認 / 適用の進行状態とワーカースレッド、結果ごとのステータス・トーストの文言
        hotkey.rs      グローバルホットキーの登録
        hotkey_change.rs  設定画面からの割り当て変更 (検証・登録し直し・登録できなかった枠を元へ戻す)
        events.rs      トレイ / ホットキーの受信と起床
        clipboard.rs   クリップボード読み書きと世代照合
        notify.rs      トースト (訳文の出し分け)
        wakeup.rs      多重起動の検出と表示依頼
        restart.rs     UI スレッドの panic 後のプロセス再起動 (起動直後に続けて落ちたら打ち切る)
        history_writer.rs  履歴の書き込みスレッド (溜まった変更を重ねて 1 回にまとめて保存。破棄時に書き切る)
        message_box.rs  起動を続けられないときの警告 (`MessageBoxW`)
        messages.rs    ステータス・トースト・入力欄ヒント・訳し先・beam 幅・モデル説明・途中経過の一覧の文言
        status.rs      ステータス行の色分け (`StatusTone`)
        geometry.rs    ウィンドウ位置 (物理ピクセル) とサイズ (論理ポイント) の丸め
        icon.rs        トレイ / ウィンドウアイコン
      webui/           UI。wry + tao (WebView2) の上で `ui/` の画面を出す
        mod.rs         イベントループ。画面の操作・トレイ・ホットキー・翻訳スレッドの通知をループへ積んで処理する
        controller.rs  状態と操作 (ウィンドウの開閉、画面からの操作、クリップボード往復、トレイ・ホットキー)
          translate.rs  テキスト翻訳の依頼・取り消し・差し替えとクリップボード翻訳の書き戻し、モデルの再取得、翻訳スレッドの通知
          page.rs      翻訳ウィンドウの中の画面 (テキスト・ファイル・履歴・用語集・設定) の切り替えと経過時間の数え直し
          input.rs     入力欄・方向・ビーム幅・モデルの変更、コピー・貼り付け・入れ替え、翻訳の取り消し
          hints.rs     入力欄から決まる案内 (自動判定・長い文の注意) の作り直し
          state.rs     画面とトレイメニューへ送る状態の組み立て
          window.rs    翻訳ウィンドウの表示・非表示・終了
          history.rs   履歴の画面 (戻す・消す)
          glossary.rs  用語集の画面 (追加・削除・保存)
          file.rs      ファイル翻訳の画面 (ドロップ・ダイアログ・ジョブの開始と取り消し・保存したファイルを開く)
          settings.rs  設定画面 (項目の変更と保存、途中経過、ホットキーのキー入力待ち、同梱文書と外部ページを開く)
          update.rs    更新確認 / 適用をステータス・トレイ・終了へつなぐ (起動時の自動確認を含む)
          persist.rs   設定・履歴の保存と、保存失敗のステータス・通知・各画面への報告
          startup.rs   起動時の準備 (翻訳スレッド・トレイ・ホットキー・履歴の書き込みスレッド)
        view.rs        画面へ送る状態のスナップショット (`ViewState` / `WorkspaceMode` / `HistoryView` / `GlossaryView`)
          file.rs      ファイル翻訳の画面へ送る状態 (`FileView`)
          settings.rs  設定画面へ送る状態 (`SettingsView`)、オン・オフの項目と外部ページの名前
        ipc.rs         画面から届く操作 (`UiMessage`)。埋め込んだ画面以外からのものは捨てる
        assets.rs      埋め込んだ `ui/dist` の配信 (独自プロトコル `http://lokutrans.localhost/`、CSP 付き) と、移ってよい URL の判定
        window.rs      翻訳ウィンドウ (tao) と WebView2 (wry)、位置とサイズ
      engine/          言語判定・文分割・取得 / 推論スレッド・PDF・テキスト・HTML・Word ファイルの翻訳
        detect.rs      日英の自動判定と翻訳方向 (`TranslationDirection` / `DirectionMode`) の解決
        detect/
          direction.rs   翻訳方向の型 (`TranslationDirection` / `DirectionMode`) の表示名・コード・変換
          script.rs      文字種 (仮名・漢字・ハングル) による日英の判定と自信
          languages.rs   訳せる 30 言語 (`Language`) と言語の組。保存と画面には言語コードを使う
          multilingual.rs  Hy-MT3 向けの多言語の原文推定 (whatlang と仮名・ハングル・簡体字と繁体字の字)
        hyphen.rs      行末ハイフンが単語の分割か複合語かの判定 (PDF 抽出と折り返し結合で共用)
        layout.rs      改行・空行・行頭記号を保つ行構成 (行の本文だけを文分割へ渡す)
        sentence.rs    文分割・節分割 (読点・カンマ・セミコロン) と方向別の結合
        output.rs      PDF・テキスト・HTML・Word 共通の保存先と出力形式 (`OutputSpec`)・保存するパスの決定・同名を避ける番号付け
        pipeline.rs    テキスト・HTML・Word の翻訳の共通の流れ (`run`: 解析 → 翻訳 → 書き戻し → 保存。形式の差し込み方は「ファイル翻訳」)
        placeholder.rs  HTML と Word の段落が共有する、退避した並びのプレースホルダへの割り付け (`Pieces`) と、訳文からの照合 (`scan`。1 文字だけ崩れた綴りも当てる)
        source.rs      翻訳するファイルの内容 (`SourceFile`)。1 度だけ読み、途中経過の識別子と翻訳の両方に同じ内容を渡す (読んだ後の書き換えで食い違わない)
        filesize.rs    ファイルの大きさが形式ごとの目安を超えていないかの確認 (`size_warning`。超えても翻訳は止めない)
        resume.rs      ファイル翻訳の途中経過 (`ResumeStore`)。訳した断片を方向と原文で引けるよう覚え、DPAPI で暗号化して `resume/` へ保存する (保存の形式は「ファイル翻訳」の途中経過)
        property_tests.rs  文分割・行構成・言語判定の入力耐性テスト (proptest。テスト時のみ)
        pdf/           PDF を見た目のまま翻訳 (`translate_pdf`)
          extract.rs   テキスト片 → 行 → 段落ブロック、行頭記号・節番号の分離、訳さないブロックの判定
          content.rs   コンテンツストリームの読み取りと、文字を描く命令の差し替え
          forms.rs     フォーム XObject の中の文字を `lopdf` で消す (呼び出しごとに複製する)
          orient.rs    回転した文字を正立させる座標系の変換
          typeset.rs   訳文の折り返し (英単語・禁則) と、行間を詰める / 縮小して枠へ収める
          compose.rs   訳文を置く位置と枠 (右・下へ広げる範囲)、消すオブジェクト、描き直すブロック
          font.rs      訳文の書体の選択 (BIZ UDPゴシック → 游ゴシック → メイリオを基本に、グリフが無い文字は Segoe UI・Segoe UI Symbol などで補う)・計測・サブセット化 (allsorts)
          document.rs  `pdfium.dll` の読み込みと PDF の読み取り・書き換え・保存・左右並べ (pdfium-render)
          outline.rs   左右に並べた PDF へ、元のしおりを付け直す (lopdf。PDFium にしおりを作る API が無いため)
        textfile/      テキスト・Markdown・字幕 (SRT・WebVTT) を翻訳 (`translate_text_file`)
          encoding.rs  文字コードの判定 (BOM・UTF-8・Shift_JIS) と UTF-8 での書き出し
          document.rs  本文を訳す段落と訳さない部分に分け、訳を元の行構成へ戻す (フロントマター・コードブロック・HTML ブロック・表のセル・対訳)
          document/subtitle.rs  字幕のキューの本文だけを訳す単位にし、番号・タイムコード・設定と両端のタグを残す
          inline.rs    インラインコード・リンクの宛先・URL・字幕のタグなどをプレースホルダへ退避し、訳したあとに戻す
          property_tests.rs  文字コード・段落分割・記法の退避と復元の入力耐性テスト (proptest。テスト時のみ)
        htmlfile/      HTML・XHTML・MHTML を翻訳 (`translate_html_file`)
          charset.rs   文字コードの判定 (BOM・MHTML の charset・XML 宣言・`<meta>`、無ければテキストと同じ判定)
          dom.rs       html5ever / xml5ever での読み込みと直列化 (`<template>`・DOCTYPE・XML の名前空間を保つ)、charset・lang・base の書き換え
          segment.rs   訳す単位 (`Unit`) と、タグの退避・訳文からの書き戻し (プレースホルダの割り付けと照合は `placeholder.rs`)
            scan.rs    本文のインラインの並びと属性を訳す単位として集める (要素の扱いの分類を含む)
            rebuild.rs  退避した並びから木を組み直す (入れ子の確認・端の空白をタグの外へ出す)
            text.rs    空白・文字種の判定と空白の詰め込み
          mhtml.rs     MHTML の部分の読み取り (quoted-printable / base64) と、ルートの HTML の入れ替え・左右の枠の追加
          frames.rs    原文と訳文を左右の `<iframe>` に並べるページ
          property_tests.rs  HTML・MHTML の読み込みと訳文の書き戻しの入力耐性テスト (proptest。テスト時のみ)
        wordfile/      Word 文書 (`.docx`) を翻訳 (`translate_word_file`)
          xml.rs       元の綴りを保つ XML の木 (読み込み・差し替えを当てた書き出し・文字参照)
          paragraph.rs  段落 (`w:p`) を訳す単位にし、書式・囲み・文字でない部分の退避と訳文からの段落の組み直し (対訳の段落を含む。プレースホルダの割り付けと照合は `placeholder.rs`)
          property_tests.rs  XML の読み込みと段落の書き戻しの入力耐性テスト (proptest。テスト時のみ)
        translator/    `TranslatorService` (hub / mt スレッド)
          fetch.rs     Hugging Face 取得ワーカー
          infer/       推論ワーカー (読み込み・int8 量子化・メモリ保持)
            pipeline.rs  判定・分割・バッチ推論・結合の推論経路 (モデル読み込みと 1 バッチの推論は `InferenceBackend` に任せ、モックでテストする)
            cpu.rs     推論スレッド数 (P コアの物理コア数) と、ファイル翻訳で複製するときの並列構成
            llama/     Hy-MT3 の推論。同梱の `llama-server.exe` を子プロセスで起動し、ループバックの HTTP と起動ごとの API キーで 1 件ずつ訳させる
              prompt.rs  依頼文 (モデルカードの翻訳指示) と推奨のサンプリング設定、応答からの訳文の取り出し
              job.rs     本体が異常終了しても子プロセスを止めるジョブオブジェクト
            tokenizer.rs  系統ごとのトークナイザ (`TokenizerSpec` に従って読み込み、入力末尾の `</s>` の有無を合わせる)
          segment.rs   長い文を節に分けた断片づくり、断片の訳の再結合と切り捨て判定
          token.rs     トークン見積もり (読み込み前の長文注意)
        models/
          spec.rs      モデルの系統 (`ModelFamily`) と方向ごとの Hugging Face 固定 revision・ピンしたファイル・トークナイザの読み込み方
            pins.rs    固定 revision・SHA-256・サイズ・ファイル名の定数と、`model.bin` 以外に取得するファイルの一覧
            verify.rs  配置したファイルの有無と、ピンしたサイズ・SHA-256 との照合
          hub/         Hugging Face からの取得 (ピンしたサイズ・SHA-256 との照合)
            local.rs   ローカルにある取得途中のファイルの判定 (完了 / 途中 / 使えない) と続きからの再開
            transfer.rs  取り消しと再試行待ち。コピー本体は `lokutrans_updater::digest` に委ねる
          install.rs   配置の取り込み・取得・検証後の差し替え・中断した差し替えの復旧
          disk.rs      配置先の空き容量確認
          manifest.rs  `lokutrans-manifest.toml`
    tests/             公開 API の結合テスト
      flow/            実モデルを使わない結合テスト (リンクを 1 回で済ませるため 1 つのバイナリ `flow` にまとめる)
        main.rs        各ファイルをモジュールとして読み込む
        integration.rs  判定・分割・設定・ポータブル配置・モデル固定版の整合と、
                       固定応答による判定 → 用語集 → 分割 → 結合 → 戻しの推論経路を確かめる
        file_translation.rs  テキスト・Markdown・字幕・HTML・MHTML・Word を固定応答の翻訳器で読み込みから保存まで通す
        robustness.rs  任意の入力ファイル・段落を流しても panic せず、型付きのエラーで終わることを確かめる (proptest)
        architecture_doc.rs  このページの構成図・本文のパス・相対リンクが実在することを確かめる
      glossary_model.rs  実モデルで用語集を確かめる (#[ignore]。単独で実行するため flow の外に置く)
    ui/                画面 (Vite + TypeScript。`pnpm run build` で `ui/dist` を作り、本体の build.rs が exe へ埋め込む。ファイルの役割は「UI」の「画面のファイル」)
      index.html       翻訳ウィンドウのページ (左端のナビゲーションと、テキスト・ファイル・履歴・用語集・設定の各画面)
      src/             画面の描画と操作・バックエンドとのやり取り・状態の型 (Rust から生成した `generated/`)・見た目
      scripts/        npm 依存のライセンス確認 (`check-licenses.mjs`)
      test/           画面のテスト (`node --test`。書き方は [品質チェック](quality.md))
  lokutrans-updater/   更新の確認・検証・適用と更新プログラム (`lokutrans-updater.exe`)。
                       更新プログラムは単体で `%TEMP%` へコピーして動かすため、翻訳エンジンなど本体の依存を持たない
    Cargo.toml         更新処理のパッケージ (ライブラリ `lokutrans_updater` とバイナリ `lokutrans-updater`)
    build.rs           署名公開鍵の埋め込みと、更新プログラムの Windows リソース (アイコン・版・マニフェスト)
    lokutrans-updater.manifest  更新プログラムのマニフェスト (Common Controls v6・`asInvoker`)
    src/
      lib.rs           公開 API (確認・更新プログラムの起動と待機・起動完了の通知・ポータブル判定)
      main.rs          更新プログラムのエントリポイント
      types.rs         更新情報・アセット・配布形態 (MSI / ポータブル)・準備済みの配布物の型
      error.rs         更新の型付きエラー
      check/           GitHub API による更新確認
        asset.rs       配布形態 (MSI / ポータブル) とアーキテクチャに合うアセットの選択
        evaluate.rs    レスポンスから更新の有無を判定 (タグ・アセット名・ダイジェスト・宣言サイズの検証)
        version.rs     タグ文字列の正規化 (先頭の `v` の除去) と SemVer の解釈
      net.rs           HTTP 通信の補助 (無通信の上限を読み取りごとに測る `Agent`。本体のモデル取得も使う)
      http.rs          タイムアウト付きの HTTP クライアント (リダイレクト先を HTTPS に限定)
      digest.rs        サイズ上限付きコピー (読みながら SHA-256 を計算) と 16 進化 (本体のモデル取得も使う)
      verify.rs        ダウンロードのサイズ上限と SHA-256 検証
      signature.rs     minisign 署名と信頼コメントの検証
      validate.rs      サーバー由来のタグ・バージョン・アセット名のパス要素検証
      prepare.rs       ダウンロード・検証・展開 (インストール先には触れない) と作業先の掃除
      msi.rs           導入先 (`APPLICATIONFOLDER`) の確認と `msiexec /qn` によるインストール
      installed.rs     インストール後の `lokutrans.exe` の版の読み取り
      session.rs       本体から更新プログラムを `%TEMP%` へコピーして起動し、終了の依頼を待つ。起動完了の通知
      named_event.rs   本体と更新プログラムの間の名前付きイベント
      resident.rs      常駐アプリの終了の依頼・終了待ちと、起動・起動完了の確認
      app/             更新プログラムの本体
        mod.rs         多重起動の防止・ログ・画面の表示
        args.rs        本体から渡される引数の解釈
        flow.rs        確認 → ダウンロード → 終了待ち → インストール → 起動確認 → 結果の進行と成否の判定
        ops.rs         進行の副作用 (確認・準備・終了・インストール・起動) の実装
        page.rs        画面の各ページの文言・ボタン・閉じ方
        dialog.rs      `TaskDialog` による画面
        logging.rs     `updater.log` への出力
      replace.rs       ポータブルの差し替え (更新プログラムからの適用。差し替え中の名前付きミューテックス・一時フォルダの削除予約) と、中断された更新の起動時の復元
        payload.rs     退避付きのファイル差し替えと巻き戻し、中断された更新の退避の収め方、更新の記録 (`.update-manifest`)
      system_exe.rs    `msiexec` などシステムフォルダ配下の実行ファイルのフルパス解決
      paths.rs         ポータブル判定 (マーカーとデータフォルダの名前) と実行ファイル検出
      test_support.rs  ユニットテスト共通の一時ディレクトリ (テスト時のみ)
      mock.rs          GitHub API / GitHub Releases 互換のローカル HTTP モック (テスト時のみ)
      flow_tests.rs    確認 → 検証 → 準備の通しテスト
scripts/
  windows/             開発者向けエントリポイント (build / check / release など)
  common/              windows/ のスクリプトが読む共通ヘルパー (一覧は [スクリプトと同梱文書](scripts.md))
  templates/           THIRD_PARTY_NOTICES の雛形と、cargo-about が扱わない素材の表示
  tests/               スクリプトのテスト (`check-helpers.tests.ps1`: `-Quick` のレーン判定・並列実行・リリースの再開。check.ps1 の supply レーンが実行する)
  git/hooks/           Git フック (pre-commit で cargo fmt --check、pre-push で check.ps1。install-hooks.ps1 で有効化)
  make-icon.py         アプリアイコンと MSI 用ビットマップの再生成
docs/user/             利用者向けドキュメント (mdBook の原稿。MSI / ポータブル ZIP に HTML で同梱)
  images/              画面の配置図と操作の流れ図 (手書きの SVG)
docs/dev/              開発者向けドキュメント (このガイド。配布物には同梱しない)
keys/update-signing/   更新署名の minisign 公開鍵 (`*.pub`。`crates/lokutrans-updater/build.rs` が埋め込む)
assets/                アイコンと MSI 用ビットマップ
wix/                   MSI テンプレートと日本語文字列 (docs\ の断片は生成して追加する。bin\lokutrans-updater.exe・bin\pdfium.dll・bin\vcomp140.dll・bin\llama\ を同梱する)
about.toml             cargo-about の設定 (THIRD_PARTY_NOTICES の生成)
Cargo.toml             ワークスペース (パッケージを持たない。版・依存の版・Lint 方針・プロファイルを共有)
package.json           pnpm ワークスペースのルート (`packageManager` で pnpm の版を固定。Markdown・未使用コード・依存の監査の依存とスクリプト)
pnpm-workspace.yaml    pnpm ワークスペースのメンバー (`crates/lokutrans/ui`) と依存のビルドスクリプトの許可
pnpm-lock.yaml         ワークスペース全体のロックファイル
.npmrc                 `engine-strict=true` (古い Node での `pnpm install` を止める)
.node-version          Node の版 (26)
.markdownlint-cli2.jsonc  Markdown の検査 (markdownlint) の設定
knip.json              未使用の export・ファイル・依存の検査 (knip) の設定
deny.toml              cargo-deny の設定 (脆弱性・ライセンス・取得元)
rust-toolchain.toml    Rust の版 (1.100) と rustfmt / clippy / rust-analyzer / rust-src
rustfmt.toml           整形設定 (edition 2024、行幅 100)
clippy.toml            Clippy の設定 (`doc_markdown` で識別子とみなさない製品名)
.cargo/config.toml     静的 CRT と `rust-lld` の指定
.gitea/                Pull Request のテンプレートと、Gitea のマージメッセージのテンプレート (default_merge_message/。Squash は件名だけ、Merge Commit は件名と本文)
.editorconfig          文字コード (UTF-8)・改行 (LF)・字下げの共通設定
.gitattributes         テキストと判定したファイルの改行を LF にそろえ (`text=auto`)、画像・PDF・Office 文書・DLL・フォントをバイナリとして扱う
.vscode/               推奨拡張・保存時フォーマット / Clippy・タスク (`tasks.json`。品質チェック・画面のビルドなど)・デバッグ構成 (`launch.json`)
.claude/               Claude Code の設定 (settings.json)・フック (hooks/。応答の終わりに画面を作り直す `rebuild-ui.ps1`)・規約 (rules/)・スキル (skills/)
```

各モジュールの単体テストは、大きくなったものを `<モジュール>/tests.rs` (`mod.rs` なら同じフォルダの `tests.rs`) へ置きます。上の一覧には載せていません。1 ファイルは 800 行以内を目安にし、超えそうなときは責務ごとに子モジュールへ分けます。

コメント規約 (日本語・常体、`pub fn` の `# Arguments` / `# Returns` など) は [`.claude/rules/comments.md`](../../.claude/rules/comments.md) です。画面 (TypeScript) の規約は [`.claude/rules/typescript.md`](../../.claude/rules/typescript.md) です。Rust の整形は [`rustfmt.toml`](../../rustfmt.toml) (edition 2024、行幅 100) です。

## アーキテクチャ

### 起動

- 単一インスタンスを確認し、非表示のウィンドウとトレイを起こします。開発ビルド (`debug`) はインストール済み版と別インスタンスになります。ログは単一インスタンスを確保したプロセスだけが初期化します (2 つ目のプロセスがローテーションすると、先に動いているプロセスの書き込み先がずれるため)
- UI は WebView2 で開きます ([UI](#ui))
- 単一インスタンスを確保したあと、一時ファイル・途中経過・更新の作業先の掃除と、中断されたポータブル更新の復元 ([更新](#更新)) をしてから設定を読みます
- モデルは起動時には取得しません
- 前回の位置とサイズがあれば復元し、画面外なら作業領域へ戻します
- ログイン時起動は `HKCU\...\Run` へ実行ファイルを登録します。設定 ON なら起動のたびにパスを書き直し、OFF なら値が自分の実行ファイルを指すときだけ消します (MSI 版とポータブル版は同じ値名を使うため、別形態の登録は消さない)。タスク マネージャーでの無効化 (`StartupApproved\Run`) は利用者の選択として触らず、設定を OFF から ON に切り替えたときだけ解除します。開発ビルドは別の値名を使います

### UI

翻訳ウィンドウ (テキスト翻訳・ファイル翻訳)・トレイ・ホットキー・クリップボード翻訳・履歴・用語集・設定の画面・更新の確認と適用を受け持ちます。以前の egui (eframe) の画面は WebView2 の画面に置き換えました。更新の適用は更新プログラムへ任せ、更新プログラムから終了を依頼されたら位置とサイズを保存して終了し、猶予 (5 秒) を過ぎても残っていれば強制終了します。

- **構成:** ウィンドウとイベントループは tao、画面は wry (WebView2) で出します。Tauri 本体は MPL-2.0 の依存 (cssparser など) を持ち、`deny.toml` の方針に合わないため使いません。トレイ・ホットキー・クリップボード・通知・多重起動・再起動は `desktop/` に置きます。WebView2 ランタイムは OS 標準のもの (Windows 11 と更新済みの Windows 10 には入っている) を使い、同梱しません
- **状態:** 状態と操作はメインスレッドの `webui::Controller` が持ちます。画面からの操作 (`window.ipc.postMessage` の JSON)、トレイ・ホットキー・表示依頼・翻訳スレッドの通知はすべてイベントループへ積み、処理のたびに変わった状態 (`ViewState`) を `evaluate_script` で画面へ渡します。画面は届いた状態を描くだけで、文言から状態を推測しません
- **入力欄:** 画面は入力欄の内容を打鍵ごとには送らず、打鍵が止まって 150 ミリ秒 (`INPUT_SEND_MS`) 経ってから送ります。入力欄を読む操作 (入れ替え・クリアなど) の前には待っている送信を先に送り切り (`act`)、翻訳は本文を直接送るので待っている送信を捨てます。バックエンドが入力欄を書き換えたとき (貼り付け・入れ替え・クリア・クリップボード翻訳) だけ `inputRev` を進め、`ViewState` の `input` に全文を載せます (それ以外は `null` で、打鍵のたびに全文を送り返さない)。画面はそのときだけ上書きします。画面は入力欄を送るとき (`SetInput`) に最後に反映した `inputRev` を添え、バックエンドは現在の値と違うものを捨てます (書き換えの前に打った内容が遅れて届き、書き換えた入力欄を古い文へ戻さないため)。出力欄も同じく、書き換えたときだけ `outputRev` を進めて `output` に全文を載せ (進捗のたびに全文を送らない)、画面は最後に受け取った内容を持っておきます。訳し先・自動判定・長い文の注意は、打鍵が止まって 250 ミリ秒 (`HINT_DEBOUNCE`) 経ってから作り直します。翻訳中は入れ替えとクリアを断ります (結果が空の欄へ戻るため)
- **画面の配信:** `ui/dist` は build.rs が exe へ埋め込み、独自プロトコル (`http://lokutrans.localhost/`) で CSP を付けて配信します。外部への通信はありません。WebView2 のデータはデータフォルダの `webview\` に置きます
- **移動の制限:** WebView は埋め込んだ画面 (`http://lokutrans.localhost/`) の外へ移らず (落としたファイルやリンク先を開かない)、新しいウィンドウも開きません。外部のページは画面から名前 (`ExternalLink`) だけを送り、バックエンドが決めた https の URL をブラウザで開きます。同梱文書も名前 (`BundledDocument`) だけを受け取り、場所はバックエンドが探します
- **ブラウザの操作:** 再読み込み (F5)・印刷 (Ctrl+P) などのブラウザのキー操作は無効にします。右クリックの既定メニューは貼り付けのある編集欄だけで使い、それ以外は画面 (`ui/src/context-menu.ts`) が「コピー」「すべて選択」だけの自前のメニューを出します。開発者ツール (F12) は debug ビルドでだけ開きます
- **画面の切り替え:** ウィンドウは翻訳ウィンドウ 1 つで、テキスト・ファイル・履歴・用語集・設定は左端のナビゲーションで切り替える画面 (`WorkspaceMode`) とします。開いている画面はバックエンドが持ち (`SetWorkspace`。トレイの「履歴」などは画面を切り替えてからウィンドウを前面へ出す)、`ViewState` には開いている画面の状態 (`history` / `glossary` / `settings`) だけを載せます。設定画面を開くたびに途中経過を読み直し、離れるとホットキーのキー入力待ちをやめます。翻訳ウィンドウで履歴か設定の画面を開いている間は経過時間 (`N分前`) を 30 秒ごとに数え直します。履歴と用語集の検索は届いた一覧を画面で絞るだけで、操作には絞る前の位置を送ります
- **一覧の食い違い:** 履歴を戻す・消す操作には行の位置に加えて記録の時刻を、用語を消す操作には語句と方向を添え、操作のあいだに一覧が変わっていれば行いません
- **用語の追加:** 画面は入力欄の語句をそのまま送り、検証と上書きの判断 (同じ方向で、ASCII の大文字小文字だけ違う語句も同じ語句とする) は `Glossary::add` に任せます。足せたときだけ `addedCount` を進め、画面はそのときだけ入力欄を空にします (入力の誤りでは入力を残す)
- **設定:** 全項目を 1 つの画面に並べ、値をまとめて送ります (`SettingsView`)。ホットキーのキー入力待ちはバックエンドが持ち (待つ間はグローバルホットキーを処理しない)、画面は押されたキーを `KeyboardEvent.code` のまま送ります (`Ctrl+Alt+KeyT` など)。割り当ての検証と登録し直しは `desktop/hotkey_change.rs` が行います
- **ファイル翻訳:** 選択・ジョブ・文言は `desktop/file/` に置きます。WebView2 はドロップしたファイルのパスをページへ渡さないため、翻訳ウィンドウの WebView に wry のドラッグ&ドロップの受け口を付け、重ねた・落としたをイベントループへ積みます。ファイルとフォルダの選択はバックエンドがダイアログで行います。保存したファイルを開く・表示する操作は、画面が示したパスが今回の結果に載っているときだけ行います
- **前面化:** tao の `set_focus` は Alt キーの押下を偽装し、続けて押した修飾キー付きのホットキーが効かなくなるため使わず、`desktop/foreground.rs` の `bring_to_foreground` (`SetForegroundWindow`) を使います

#### 画面のファイル

`crates/lokutrans/ui/` は pnpm ワークスペースのメンバーで、Node の版・ロックファイル・`packageManager` はリポジトリ直下に置きます。

| ファイル | 役割 |
| :--- | :--- |
| `index.html` | 翻訳ウィンドウのページ (左端のナビゲーションと、テキスト・ファイル・履歴・用語集・設定の各画面) |
| `ui/src/main.ts` | 外枠とテキストの画面 |
| `file.ts` / `history.ts` / `glossary.ts` / `settings.ts` | 画面ごとの描画と操作 |
| `main-logic.ts` / `file-logic.ts` / `settings-logic.ts` | 状態に依存する判定 (DOM に触れない) |
| `ui/src/bridge.ts` | バックエンドとのやり取り (`call` / `act`) と共通の部品 |
| `context-menu.ts` | 右クリックのメニュー |
| `ui/src/state.ts` | Rust から生成した `generated/` の型を公開する (手では書かない) |
| `style.css` | Fluent に寄せた共通の見た目。画面ごとに `file.css` / `history.css` / `glossary.css` / `settings.css` |
| `ui/scripts/check-licenses.mjs` | npm 依存のライセンス確認 |
| `ui/test/dom-harness.ts` | 描画と操作のテストの土台 (happy-dom へ `index.html` を読み込む) |
| `ipc-contract.test.ts` | 画面が送る操作を `fixtures/ipc-messages.json` で Rust の `UiMessage` と突き合わせる |
| `eslint.config.js` / `stylelint.config.js` / `.prettierrc.json` | ESLint・Stylelint・Prettier の設定 |

### 翻訳エンジン

`TranslatorService` が取得スレッド (`lokutrans-hub`) と推論スレッド (`lokutrans-mt`) を起こします。スレッドを作れなければパニックせず、翻訳不可としてバナーと通知を出します。

- **モデルの系統:** 取得元・ファイル構成・トークナイザの扱いは系統 (`ModelFamily`) と方向ごとの固定版 (`models::spec`) にまとめ、取得と読み込みはそれに従います。系統は `FuguMT` (既定)・`quickmt`・Hy-MT3 で、設定 (`model`) で英日・日英まとめて選びます。`FuguMT` は入力末尾に `</s>` を付け、`quickmt` は入出力別の `SentencePiece` で `</s>` を付けません。`quickmt` は `models/quickmt/{en-ja,ja-en}` に置きます。Hy-MT3 は両方向で同じ GGUF 1 ファイル (トークナイザを含む) を `models/hy-mt3` に置き (`ModelFamily::shares_directions`)、再取得も 1 回で済ませます
- **Hy-MT3 (`infer::llama`):** CTranslate2 と同じプロセスへ別の OpenMP (`libomp.dll`) と ggml を読み込まないよう、実行ファイルの隣の `llama\` にある `llama-server.exe` を子プロセスで起動します。待ち受けは `127.0.0.1` の空きポートで、起動ごとの API キーを環境変数で渡し (コマンドラインは他のプロセスから見えるため)、本体が異常終了しても止まるようジョブオブジェクトへ入れます。標準エラー出力は専用のスレッドで読み続け、準備が終わるまでの最後の 20 行 (1 行 400 文字まで) だけを持ちます。準備中に終了したとき・準備が間に合わなかったときはその末尾をログへ出し、準備が終わったら捨てて以後は残しません (推論中の出力には原文が含まれ得るため)。依頼は OpenAI 互換の HTTP で 1 件ずつ送り、依頼文はモデルカードの推奨に従います。サンプリングは同じ原文で毎回同じ訳になるよう温度 0 (貪欲デコード) とし、モデルカードの推奨 (0.7) は採りません (訳が揺れ、用語集の退避した印が崩れやすくなるため)。繰り返しは `repeat_penalty` で抑えます (`llama::prompt`。beam 幅は使わない)。応答はストリーミング (Server-Sent Events) で別のスレッド (`lokutrans-llama`) が読み、推論スレッドは待つあいだ取り消し印を確かめます。取り消すと推論スレッドはすぐ戻り、読むスレッドは次のデータが届いた時点で接続を閉じます。`llama-server` は切断を見て推論をやめるので、サーバーは落とさず、次の依頼でモデルを読み込み直しません。ただし最初のデータが届く前 (原文の読み込み中) に取り消したときは、サーバーが切断に気づかず読み込みを続けて次の依頼も待たせるため、サーバーを止め、次の翻訳で起動し直します。訳す単位は文ではなく行 (段落) で (`Granularity::Paragraph`)、英日・日英以外の言語の組も扱います (`InferenceBackend::multilingual`。原文の推定は `detect::multilingual`)。常駐 OFF なら訳し終えるたびにサーバーを止めます。デバッグビルドは環境変数 `LOKUTRANS_LLAMA` で `llama-server.exe` の場所を上書きできます
- **系統の切り替え:** テキストの画面の上端と設定の「モデル」から変えます。`SetModel` で推論スレッドへ送り、載っているモデルを外して次の依頼から切り替えた系統を取得・読み込みします。UI は再取得・ファイル翻訳・更新の最中は切り替えさせず、テキスト翻訳中なら取り消します。途中経過の識別子には系統ごとの固定 revision を含めます (`FuguMT` の値は系統を足す前と同じ)
- **取得:** 翻訳する方向だけを取得します。取得前に配置先の空き容量を確認し、空き不足または空き確認失敗なら書き込み前に止めます。取得は接続・無通信タイムアウト付きで、設定またはトレイからチャンクの合間に中断できます
- **読み込み:** 常駐 ON なら読み込んだ方向をメモリに残します。方向を切り替えても、前の方向は外しません。読み込み時は保存形式 (英日 float16 / 日英 float32) に依らず `ComputeType::INT8` で量子化し、CPU で推論します (`infer` の `cpu_config`)。CTranslate2 は oneDNN (行列演算) と MSVC の OpenMP (並列化) でビルドし、ruy より約 5 倍速いです
- **スレッド数:** P コアの物理コア数に合わせます (ハイブリッドでない CPU は物理コア数。CTranslate2 の既定 `min(4, 論理コア数)` は下回らない)。E コアや SMT の論理コアまで使うと遅くなるため数えません。環境変数 `OMP_NUM_THREADS` があるとき、またはコア構成を取れないときは CTranslate2 の自動選択に任せます (`infer::cpu`)
- **モデルの複製:** 段落翻訳 (`TranslateSegments`、ファイル翻訳) のときだけ、総スレッド数が 8 以上ならモデルを 2 つに複製してスレッドを等分します (`Config::device_indices` に CPU の番号 0 を重ねて指定し、複製ごとに重みを持つので常駐メモリがほぼ倍になる)。複製数の違うモデルが載っていれば、旧を外してから読み直します (`InferWorker::is_loaded`)。複製したモデルが載っているあいだに依頼が 5 秒途絶えたら、推論スレッドが対話用の 1 つへ読み直してメモリを戻します (`InferWorker::next_command` / `revert_replicas`)。ファイルを続けて訳すときの読み直しを避け、ファイル直後以外の対話翻訳を待たせません
- **トークン数:** 長文の分割と入力上限は入力側、訳の出力上限は出力側の `SentencePiece` で数えます (`InferenceBackend::count_output_tokens`)
- **beam 幅:** 設定 (`beam_size`、既定 4) で、設定画面の「モデル」から変えます。`SetBeamSize` で推論スレッドへ送り、次の依頼のバッチ推論から効きます (実行中の翻訳は変えない)。ファイル翻訳中と、beam 探索を使わない Hy-MT3 を選んでいる間は変えさせません (`view::beam_blocker`)。Hy-MT3 では途中経過の識別子にも beam 幅を含めません

#### 翻訳の流れ

1. GUI / `Ctrl+Alt+T` からの要求はチャネル経由で推論スレッドへ送ります。未読み込みなら取得完了を待ってから訳します。翻訳中の再依頼は最新 1 件へ差し替えます
2. `TextLayout` で行構成 (改行・空行・字下げ・行頭記号) を取り出し、行の本文だけを文分割します
3. 自動方向は仮名を重視した文字種スコアを文ごとに当てて日英を決め (`resolve_sentence_direction`)、自信が低い文・語数の少ない英語は文書全体の方向に従わせます
4. 用語集は文ごとの方向でプレースホルダへ退避し、訳したあとにエンジンが戻します (アプリは用語集の複製と方向モードを渡すだけ)。長い語句から当て、同じ語句 (大文字小文字違いを含む) は方向を絞った登録を「両方向」より優先して 1 件だけ使います
5. 同じ方向の文をまとめて、1 つの作業単位あたり最大 8 文 (目安 2,000 文字) をモデルの複製の数だけ束ねたバッチ (複製なしなら 8 文、2 つなら 16 文) ずつ翻訳し、CTranslate2 が `max_batch_size` = 8 で分けて複製ごとに並列に処理させます。CTranslate2 では取り消しがバッチの合間に効くので、複製があるとき反応は遅くなります (Hy-MT3 は推論の途中でも止まる)。文書全体の方向を最後に訳します (モデルの入れ替えを減らし、常駐で残る方向をそろえる)
6. 結合は同じ行の文を前後の方向に応じた区切り (`join_directed_translations`) でつなぎ、元の行構成へ戻して結果にします。成功した翻訳は、設定が ON なら履歴へ残します
7. エンジンの進捗・完了は `EngineEvent` の `tone` で色を渡し、UI は文言から推測しません

#### 長い文

- 256 トークンを超える文は `SegmentPlan` で読点・カンマ・セミコロンの位置に分け、256 トークン以内に詰めた断片ごとに訳してから、途中の文末記号を読点・カンマに置き換えて 1 文の訳へ戻します。トークン数は読み込み済みモデルの `SentencePiece` で数えます
- 断片が入力 1024 / 出力 512 トークンに届いた文は切り捨て疑いとして UI へ出します
- 訳す前の入力欄の注意は文字種による見積もり (`estimate_spm_tokens`、日本語は実際より多め) で、区切りの無い部分が 512 トークン相当以上の文だけに出します
- Hy-MT3 (`Granularity::Paragraph`) は 1024 トークンを超える段落を同じく節に分け、区切りの無い節は `split_forced` で上限に収まる長さ (空白があればその直後) に強制的に分けます。文脈 8192 トークンを超えて推論が失敗するのを防ぎます。英字の連なり (用語集のプレースホルダなど) の途中では切らず、強制分割した断片の訳は文末記号や読点・カンマを足さずにつなぎます (`Join`)。FuguMT / quickmt は強制分割せず、上の長文注意の対象のままです
- Hy-MT3 は `SentencePiece` を持たないため、トークン数を `estimate_spm_tokens` で見積もります。出力の上限 (`max_tokens`) は原文の見積もりの 3 倍を 256〜4096 に収めた値で、トークン数からの切り捨て疑いは出さず、応答の `finish_reason` が `length` のときだけ切り捨てとして UI へ出します (`InferenceBackend::reports_truncation`)

### 更新

- **確認:** GitHub API の最新リリース (`/repos/{owner}/{repo}/releases/latest`) を認証なしで照会します。ドラフトとプレリリースは API 側で対象外になります。通信は名前解決・接続・送信・応答待ち・無通信に上限を付け、サーバが応答しないときは「タイムアウト」として止めます。認証なしの API は接続元 IP ごとに回数が制限されるため、`403` / `429` では時間をおくよう案内します。`X-GitHub-Api-Version` は、版のサポート終了後に配布済みのアプリが更新できなくなるため送りません。SemVer 順ではプレリリース (`2.1.0-rc.1`) が正式版 (`2.0.0`) より新しくなるため、正式版で動いているときは、タグのプレリリース識別子か API の `prerelease` のどちらかが立った版を更新として案内しません
- **ダウンロード:** アセットと署名は GitHub Releases (`/{owner}/{repo}/releases/download/{tag}/{asset}`) から認証なしで取得します。リダイレクト先も HTTPS に限り、ダウンロード中は宣言サイズと絶対上限 (512 MiB) で打ち切ります。作業先は `%TEMP%\lokutrans-update` で、起動時に `cleanup_stale_update_work_dirs` が最終更新から 24 時間以上経ったものを消します
- **検証:** 完了後にサイズ・SHA-256 と minisign 署名 (埋め込み公開鍵・信頼コメント) を検証してから適用します
- **適用:** 本体は実行フォルダの `lokutrans-updater.exe` を `%TEMP%\lokutrans-update\updater-*` へコピーして起動し (自身も差し替え対象になるため)、別スレッドで終了の依頼を待ちます。更新プログラムは `TaskDialog` の画面で進行と成否を示し、次の順に進めます
  1. 最新リリースを確認し直します (本体で確認済みのため、更新するかは改めて聞かない)
  2. MSI ならインストール先が導入済みの製品の `bin` と一致するか確かめます (`MsiEnumRelatedProductsW` / `MsiGetProductInfoW`。別のフォルダへ複製した exe からは更新しない)
  3. 本体を動かしたままダウンロード・検証・展開します。ここまでで失敗・中止したら本体には触れません
  4. 名前付きイベントで本体へ終了を依頼し、プロセスと多重起動検出のミューテックスが無くなるまで待ちます (最大 2 分)。本体は通常の終了処理 (ウィンドウ位置の保存) を通し、5 秒以内に終了しなければ強制終了します (`EXIT_GRACE`)。適用中はファイル翻訳を始めないため、終了の確認は出ません
  5. MSI は `msiexec /i … /qn /norestart APPLICATIONFOLDER=…` で画面を出さずにインストールします (詳細ログは本体のログと同じフォルダの `updater-msi.log`)。ポータブルは差し替え中のミューテックスを持って実行フォルダへコピーします (`data\` は保持)
  6. インストール後の `lokutrans.exe` の版が更新先と一致するか確かめ、新しい版を起動して常駐の完了 (本体がトレイを作ったあとの名前付きイベント) を待ちます (最大 1 分)。確認できたときだけ成功と表示します
  7. 失敗・中止したときは理由と現在の版を表示し、本体が終了していれば起動し直します。Windows の再起動が要るときは成功と区別して知らせます
- **ポータブルの差し替え:** 更新プログラムは差し替え中を示す名前付きミューテックスを持ちます。新ファイルを `.update-backup/.update-staging` へコピーしてから、上書き・削除する旧ファイルを差し替え先直下の `.update-backup` へ退避し、新ファイルを本名へ rename して差し替え、実行ファイルは最後に置き換えます (途中で止まっても旧版は起動できる)。ファイルの移動と削除が共有違反・アクセス拒否になったときは、間を空けて数回やり直します。失敗したら退避から巻き戻します。前回の更新で入れたファイルは `.update-manifest` に記録し、新版に無いもののうち記録にあるものだけを消します (利用者が置いたファイルと `data\` は残す)。終わった退避は `.update-backup.done` へ改名してから消します
- **中断からの復元:** 更新プログラムが差し替えの途中で強制終了されて `.update-backup` が残ったときは、次の起動で `recover_interrupted_portable_update` が収めて通知します。退避に実行ファイルがあれば差し替えは済んでいるので新版のまま退避を捨て、無ければ更新が新たに置いたファイル (退避直下の `.update-created` に記録) を消し、退避で旧版へ戻します。差し替えの実行中 (ミューテックスがある) の退避は作業中のものなので触りません。削除の途中で残った `.update-backup.done` は消すだけにします
- 適用はアプリを終了させるため、ファイル翻訳中は受け付けず、適用中はファイル翻訳も始めません

### ファイル翻訳

UI のファイル翻訳スレッド (`lokutrans-file`) が、拡張子で次の関数を選び、ファイルごとに順に回します (複数のときは 1 つが失敗しても残りを続け、取り消しはそこで止める)。推論スレッドを共有するため、ファイル翻訳中はテキスト翻訳とモデル再取得を受け付けません。保存先と出力形式は全形式で共通の `OutputSpec` です。訳文と左右に並べたものの両方を保存するときは、書き出す前に両方を作り終え、書き出しに失敗したら先に書いた方も消します (失敗した結果に載らないファイルを残さない)。

| 形式 | 関数 |
| :--- | :--- |
| PDF | `pdf::translate_pdf` |
| テキスト・Markdown・字幕 | `textfile::translate_text_file` |
| HTML・XHTML・MHTML | `htmlfile::translate_html_file` |
| Word | `wordfile::translate_word_file` |

PDF 以外は `pipeline::run` の共通の流れ (読み込んだ内容の解析 → 翻訳 → 書き戻し → 保存) を通ります。形式ごとの違いは `FileHandler` / `LoadedFile` を実装して差し込み、書き戻しの結果は `Outcome` / `Tally` で数えます。形式を足すときはこのトレイトを実装し、上の表と、拡張子での振り分け (`desktop/file.rs` と `desktop/file/job.rs`) にも加えます。

途中経過:

- 各ファイルの前に `resume::ResumeStore` を開き (「翻訳」は `ResumePolicy::Fresh`、「続きから再開」は `Resume`)、`TranslatorService::with_resume` で途中経過付きのハンドルにして渡します
- 推論スレッドの `translate_group` は、用語集を退避・分割した断片が途中経過にあれば推論せずに使い、訳したバッチを途中経過へ足します
- 完了待ちのあいだ 10 秒ごとに増えた訳を書き出し、保存できたら消し、失敗・取り消しでは書き出して残します。終了確認で終えるときは UI スレッドからも書き出します
- 書き出しは、2 回目からは前回から増えた訳だけを、長さ付きの暗号化した記録として末尾へ追記します。最初・読み直した後・記録が 256 個に達したとき・保存に失敗した後は全件を原子的に書き直します。追記の途中で落ちて欠けた末尾は読み飛ばします
- 入力ファイルと条件 (方向・用語集・beam 幅・系統と固定 revision) の SHA-256 が前回と違えば使いません

#### PDF

- **読み込み:** `pdfium.dll` (実行ファイルと同じフォルダ。デバッグビルドは環境変数 `LOKUTRANS_PDFIUM` で上書き可) をプロセスで一度だけ結び付け、PDF をメモリへ読みます
- **抽出:** ページのテキストオブジェクトを文字単位で取り出して列の切れ目で片に分け、行・段落ブロックへまとめます。ページ上下の帯にあり、別のページに同じ位置・同じ文字列 (数字は区別しない) があるブロック (ヘッダ・フッタ) と、語の無いブロックは訳しません。訳さなかった数は `PdfSummary::kept_blocks` に載せます
- **翻訳:** 訳すブロックの本文を `TranslatorService::translate_segments` へまとめて渡し、推論スレッドは全段落の文を方向ごとにバッチ翻訳して段落ごとに組み直します (進捗は `SegmentProgress` で返す)
- **回転した文字:** 文字の行列から向き (90° 単位) を求め、向きごとに正立する座標系 (`orient.rs`) へ写して組み立てと配置を行います。斜めと裏返しの文字は触りません
- **フォーム XObject:** `PDFium` はフォーム内のオブジェクトの削除を保存へ反映しないため、訳す文字の描画命令は `forms.rs` が `lopdf` で取り除きます。`PDFium` が保存し直したバイト列を読み、呼び出しごとにフォームを複製して書き換えてから、その文書へ訳文を書き込みます。子オブジェクトの数が `PDFium` と一致しないフォームと、暗号化された PDF は対象外です
- **書き込み:** 訳したブロックのオブジェクトを消し、ブロックの左上から右・下へほかのブロックに重ならない範囲へ訳文を流し込みます (まず元の段落の高さで 85% まで縮小、無理なら下の空きへ広げて 50% まで)。PDFium はページを作り直すときに ICC などの色空間の色を落として黒にすることがあるため、消すオブジェクトがあるページは、書き換え前に全オブジェクトの塗り・線の色を RGB で明示し直します。訳文の書体は使った文字だけにサブセット化して埋め込み、`persist::write_atomic` で保存します
- **左右に並べる:** 出力形式 (`FileLayout`) が並べる形式を含むときは、書き換え前の PDF をもう一度開いておき、`document::side_by_side_bytes` で別ファイルにも保存します。50 ページずつの塊ごとに、原文と訳文のページを 1 回ずつまとめて取り込んで交互に重ね、`FPDF_ImportNPagesToOne` で 2 ページ 1 枚に並べ直します (中央に縦線を引く)。`FPDF_ImportNPagesToOne` の用紙の大きさは一括で 1 つしか指定できないため、塊の最大の大きさまで各ページの表示範囲に余白を足して等倍で並べ、用紙を原文ページ 2 枚分に切り出します。ページを 1 枚ずつ取り込むとフォントなどの共有資源が複製されて出力が膨らみ、全ページを 1 つの文書に入れるとページの再生成が文書の大きさに比例して遅くなるため、塊で処理します。PDFium にしおりを作る API が無いので、元のしおりは `outline::attach` が lopdf で並べた PDF へ付け直します (付け直しに失敗しても並べた PDF は保存する)
- **進み具合:** 読み取り 10%・翻訳 70%・書き込み 10%・並べて保存 10% (`PdfProgress::Combining`)

#### テキスト・Markdown・字幕

- **読み込み:** ファイルを丸ごと読み (大きさでは断らない。目安を超えたファイルの警告は UI が選択時に `filesize::size_warning` で出す)、BOM → UTF-8 → Shift_JIS の順に文字コードを判定します (`encoding`)
- **段落:** `Document::parse` が改行コードを `\n` にそろえて空行で段落に分け、段落を `TranslatorService::translate_segments_wait` へまとめて渡します (行構成は既存の `TextLayout` が保つ)
- **Markdown:** フロントマター・コードフェンス・字下げコード (箇条書きの外だけ)・HTML ブロック・参照リンクの定義を訳さない `Raw` にし、見出しを単独の段落、表をセルごとの `Cell` にします。タスクの印 (`[ ]`) は `TextLayout` が行頭記号の一部として残します
- **記法の退避:** モデルへ渡す前に `inline::protect` がインラインコード・リンクの宛先・インライン HTML・脚注の参照・URL を用語集と同じ流儀のプレースホルダへ退避し (近くに並ぶものは 1 つにまとめ、`<kbd>` などコードを表すタグは中身ごと退避する)、訳したあとに `Protected::restore` が戻します。リンクの `[` を落とした訳は補い、プレースホルダが消えた段落は原文のまま残して件数を UI へ返します (`kept_original_blocks`)
- **保存:** UTF-8 で、入力が BOM 付き UTF-8 のときだけ BOM を付けます。出力形式の「並べる」は、訳が原文と違う段落の原文のあとに空行を挟んで訳文を置く対訳 (`RenderStyle::Bilingual`) になります
- **字幕:** `.srt` `.vtt` (`TextFormat::Subtitle`) は同じ経路で、`document/subtitle.rs` が空行で区切ったブロックのうちタイムコード (`-->`) を持つものをキューとし、番号・識別子・タイムコード・設定を `Raw`、本文を `Cue` にします (タイムコードの無い `WEBVTT` 見出し・`NOTE`・`STYLE` は `Raw`)。本文の両端のタグと隣の空白は訳す文字列から外して訳文の前後へ置き、文中のタグ・`{\an8}` の指定・文字参照は `inline::protect` が退避します。字幕の対訳は、空行でキューが終わるため、原文の次の行に訳文を置きます

#### HTML・XHTML・MHTML

- **読み込み:** ファイルの大きさでは断りません (HTML・XHTML は 16 MiB、MHTML と PDF は 64 MiB が `filesize` の警告の目安)。MHTML は `mhtml::Archive` が境界で部分に分け、ルート (`start` の指す部分、無ければ最初の HTML 部分) の転送符号化を解きます。文字コードは BOM → MHTML の `charset` → XML 宣言 (XHTML) → 先頭 4 KiB の `<meta>` の順に宣言を探し、無ければテキストと同じ判定にします。宣言された文字コードと中身が合わなければ断ります (`charset`)。HTML は html5ever、XHTML は xml5ever で `RcDom` に読みます
- **訳す単位:** `segment::collect` が属性 (`title`・`aria-label`・`alt`・`placeholder`・`<meta name="description">`) と本文を訳す単位に分けます。本文はブロック要素・`<br>`・訳さないブロック (`<pre>`・`<title>`・`<head>` など) で区切ったインラインの並びを 1 段落とし、インライン要素 (`<a>`・`<em>` など) の開始・終了タグと中身ごと残す要素 (`<code>`・`<img>`・`<script>`・`<svg>`・`translate="no"`・`class="notranslate"`) と URL を、用語集と同じ流儀のプレースホルダへ退避します (空白だけを挟んで続くものは 1 つにまとめ、段落全体を包むタグと端の画像などは外に出す)
- **書き戻し:** プレースホルダを元の要素に戻して入れ子を確かめ、元の節を使い回して木を組み直します。モデルが 1 文字だけ崩した綴りも当てます。タグを戻せないときは、文字がすべてリンクなどの中にある段落 (ナビなど) はタグの間の語句ごとにもう一度訳し、それ以外は戻せなかったタグだけを外して訳文を使います (`simplified_blocks`)。残す要素や URL が消えた段落は原文のまま残します (`kept_original_blocks`)
- **保存:** `<meta>` の charset と XML 宣言を UTF-8 に、ルートの `lang` / `xml:lang` を訳文の言語に書き換え、UTF-8 で書き出します。rcdom の直列化は `<template>` の中身と DOCTYPE の識別子を落とし、xml5ever の直列化は接頭辞付き属性の名前空間宣言を落とすため、直列化は自前で木をたどります (`dom::Tree`・`write_xml`)。MHTML はルートの部分を UTF-8 の quoted-printable で入れ替え、ほかの部分は元のバイト列のまま残します
- **並べる:** 原文と訳文を左右の `<iframe>` に置いたページになります (`frames`)。HTML・XHTML は本文を `srcdoc` に埋め込み、MHTML は並べるページをルートにして原文と訳文を `Content-ID` で引く部分として足し、相対パスを元の URL で引けるよう両方に `<base>` を置きます

#### Word

- **読み込み:** ファイルの大きさでは断りません (64 MiB が `filesize` の警告の目安)。`.docx` を ZIP として開き、`[Content_Types].xml` で決まる部品の種類 (部品ごとの `Override` を優先し、無ければ拡張子ごとの `Default`) から本文 (`document.main+xml`)・ヘッダー・フッター・脚注・文末脚注の部品を探します。本文は、パッケージの関係 (`_rels/.rels`) が指していればその部品に限ります (本文が無い・ZIP でない・UTF-8 の XML でないときは `TextFileError::InvalidWord`)
- **XML:** 自前の `xml::Part` で、属性・文字・コメントを元の綴りのまま木に読みます (手を加えなければ同じバイト列に戻る。xml5ever の直列化は名前空間の宣言や空要素の書き方を変えるため使わない)。本文の名前空間の接頭辞はルートの宣言から決めます (`Names`)
- **訳す単位:** `paragraph::collect` が全部品の段落 (`w:p`) を文書の順に集め、テキストボックスの中の段落も別の単位にします。段落の中の `w:r` の `w:t` を文字とし、`w:rPr` と囲み (`w:hyperlink`・`w:ins`・`w:smartTag`・`w:fldSimple` など) の組を書式として、同じ書式の連なりをつなぎます (`w:proofErr`・任意ハイフン・前回の改ページ位置は捨てる)。文字の最も多い書式を段落の基本とし、ほかの書式の部分を始まりと終わりのプレースホルダで挟みます。タブ・画像・脚注の参照・フィールドの印と命令・ブックマーク・削除した文字など文字でない部分は、元の `w:r` の書式で包んでプレースホルダへ退避し (続くものは 1 つにまとめる)、段落の端のものと段落全体を包む書式は訳さずに前後へ置きます。URL も退避します
- **書き戻し:** HTML と同じ照合 (1 文字だけ崩れた綴りも当てる) で並びを戻し、書式の対応と文字でない部分の順が元のままなら、書式ごとに `w:r` を作り直して囲みでまとめた段落に差し替えます。書式だけを戻せなければ書式を外し (`simplified_blocks`)、文字でない部分や URL が欠けたら原文のまま残します (`kept_original_blocks`)。差し替えは元の段落の要素を指す表 (`Replacements`) に入れ、書き出し時に当てるので、テキストボックスを含む段落も中の段落の訳を保ちます
- **保存:** 訳す部品だけを書き直し、ほかの部品は `raw_copy_file` で圧縮されたまま元の順に写します
- **対訳:** 出力形式の「並べる」は、各段落の前に文字と区切り (タブ・改行) だけの原文の写しを置きます。写しの段落書式からは節の区切り (`w:sectPr`) を除き、訳した段落からは段落番号 (`w:numId` を 0 にする) と前の改ページ (`w:pageBreakBefore` を 0 にする) を外して、番号が二重に進まず、原文と訳文の間で改ページしないようにします。どちらもスタイルから受け継ぐ設定を打ち消すため、外す値を明示して書きます

### ポータブルと保存

ポータブル判定は実行ファイル隣の `portable` マーカーです。起動後の最初の参照で一度だけ判定して固定するため (`paths::is_portable_mode`)、実行中にマーカーを増減しても保存先は切り替わりません。ユーザーデータは `{exe}/data` にまとめ、更新の差し替えでは上書きしません。

設定・用語集・履歴は `persist` 経由の別 TOML です。一時ファイルへ書いて `fs::rename` で差し替えます (本ファイルを先に消さない。ほかのプロセスが一瞬開いているだけの共有違反・アクセス拒否は、間を空けて数回やり直す)。異常終了で残った一時ファイル (`<名前>.<pid>-<連番>.tmp`、更新から 1 時間以上) は、起動時 (`cleanup_stale_tmp_files`。途中経過の `resume/` は `cleanup_stale_checkpoints` が同じ掃除をする) と同名ファイルの書き込み時に削除します。出力先のように起動時に走査しないフォルダに残る分は、`write_atomic` が一時ファイルを作る前にデータフォルダの `pending-tmp/` へパスを記録し (差し替え後に消す)、次の起動で `cleanup_stale_tmp_files` が記録の指す一時ファイルを消します (記録より後に作られたものだけ)。直接 `fs::write` しないでください。読み込み結果 (`TomlLoad`) は値・以後保存してよいか (`persistable`)・警告文を持ち、次のように分かれます。

| 状態 | 扱い | 保存 |
| --- | --- | --- |
| ファイルが無い | 既定値 (用語集・履歴は空) | する |
| 解析できない (TOML / UTF-8 が不正) | 隣の `.bak` へ退避してから既定値を使い、バナーを出す。既存の退避は上書きせず、内容が違えば `.bak.1` から `.bak.99` へ世代を足す (同じ内容なら再利用) | する。退避や既定値の書き戻しに失敗したときはしない |
| 読めない (`Error::Io`。共有違反など) | 退避も書き戻しもせず既定値を使い、バナーを出す | 再起動までしない (本ファイルを守るため) |

履歴だけは DPAPI で暗号化します。ファイルは先頭が `LTHLOG1\0` の識別子で、続きは「暗号文の長さ (`u32`) + 暗号文」の記録の並びです。先頭の記録が履歴の全体、以降の記録が足した履歴の追記で、読み込み時に足した順に再生します (`HistoryLog`)。翻訳を足したときは 1 件分の記録を末尾へ追記するだけで、全体は書き直しません。履歴を消したとき・記録が 64 に達したとき・追記に失敗したあと・末尾が欠けたファイルを読んだあとは、消した内容が残らないよう全体を 1 つの記録に原子的に書き直します。書き込みスレッドは書き込み先と同じ内容の履歴を持つので、追記の依頼は足した 1 件だけを渡します。鍵はアプリで持たず、保存した Windows ユーザーだけが復号できます。履歴のファイル名は `history.dat` で、識別子が無いファイルは不正として扱います。復号できない (別ユーザー / 別 PC・改ざん) 場合は「解析できない」と同じ扱いで `.bak` へ退避し、空で始めます。履歴の退避は `TomlKind::seal_backup` により、識別子の無い (暗号化されていない) 内容を DPAPI で暗号化して書くため、平文が紛れ込んだファイルも平文のまま `.bak` に残りません。

設定 (`config.toml`) は、範囲のある値を読み込み時に範囲へ収めます。TOML として壊れていれば上の表のとおり `.bak` へ退避し、TOML としては読めて一部の項目だけが不正なときは、その項目だけを既定値へ戻します (ログに項目名を残します)。

| 項目 | 範囲 | 既定 | 使い道 |
| :--- | :--- | :--- | :--- |
| `beam_size` | 1〜8 | 4 | 推論の beam 幅 ([翻訳エンジン](#翻訳エンジン)) |
| `max_docx_part_mib` | 1〜1024 MiB | 64 | Word 文書の部品 1 つを展開するときの上限。全部品の合計は上限の 4 倍まで。`SourceFile::with_max_part_bytes` 経由で `wordfile` の `read_entry` に渡す |

保存失敗はステータスと通知に出します。ホットキーの登録に失敗した枠は、直前の値 (同じなら既定) へ戻してから保存します。
