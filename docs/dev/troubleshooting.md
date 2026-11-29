# トラブルシューティング

- **初回ビルドが極端に長い:** 正常です。CTranslate2 をソースから組んでいます。`cargo clean` を避けると増分が効きます
- **CMake / C++ ツールが見つからない:** Visual Studio の C++ ワークロードと CMake を入れ、新しいターミナルでやり直してください
- **パス長エラー:** `CARGO_TARGET_DIR` を短いパスにしてください ([パスが長すぎるとき](setup.md#パスが長すぎるとき))
- **Clippy がドキュメントで落ちる:** `Result` を返す公開関数の `# Errors` (`missing_errors_doc`)、panic し得る公開関数の `# Panics` (`missing_panics_doc`)、短い要約段落 (`too_long_first_doc_paragraph`)、識別子のバッククォート (`doc_markdown`) を確かめてください。`# Arguments` / `# Returns` は Clippy では検査しませんが、[コメント規約](../../.claude/rules/comments.md) に従って書いてください
- **`cargo run` で起動したのにウィンドウが出ない:** 既定では起動時にウィンドウを出さず、トレイに常駐するだけです。トレイアイコンの左クリックか <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>W</kbd> で開いてください。開発ビルド (`debug`) はインストール済み版と別インスタンスになるため、トレイにアイコンが二つ並ぶことがあります。不要な側はトレイの「終了」で止めてください。`--release` のビルドは製品版と同じインスタンスとみなすため、製品版が起動中だとそちらのウィンドウが開くだけで終了します ([開発ビルドと製品版](setup.md#開発ビルドと製品版))
- **ログを詳しく見たい:** ログの既定レベルは `info` です。環境変数 `RUST_LOG` で変えられます (例: `$env:RUST_LOG = "lokutrans=debug"`)。panic はスレッド名と発生位置を記録し (翻訳文を含み得るため、メッセージは記録しません)、`RUST_BACKTRACE=1` ならバックトレースも残します。出力先は [データの場所](../user/data.md) にあります (debug ビルドは `%LOCALAPPDATA%\lokutrans-dev\lokutrans.log`。[開発ビルドと製品版](setup.md#開発ビルドと製品版))
- **更新アセットが取れない:** GitHub Release が公開済み (ドラフト・プレリリースでない) で、アセットごとに署名ファイルがあるか確認してください ([リリース](release.md))。認証なしの GitHub API は接続元 IP ごとに 1 時間あたりの回数が制限されているため、開発中に続けて確認すると `403` / `429` になることがあります
- **mdBook / cargo-about が見つからない・版が違う:** MSI / ポータブル ZIP の作成で同梱文書を生成するときに必要です。エラーに表示される導入コマンドを実行してください ([同梱文書](scripts.md#同梱文書))

利用者から見た症状 (モデル取得の待ち・切り捨ての注意・保存できないときなど) は [トラブルシューティング](../user/troubleshooting.md) にまとめています。
