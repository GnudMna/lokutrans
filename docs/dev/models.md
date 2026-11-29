# モデル (開発時)

取得元と固定 revision は `crates/lokutrans/src/engine/models/spec.rs` にあり、系統 (`ModelFamily`) と方向ごとに定めています。`model.bin` に加え、`config.json`・SentencePiece・語彙ファイルのサイズ・SHA-256 もピンし、Hugging Face からの取得はピンしたファイルだけをサイズ上限付きで落とします。

| 系統 | SentencePiece | 語彙ファイル |
| :--- | :--- | :--- |
| FuguMT | `source.spm` / `target.spm` | `shared_vocabulary.json` |
| quickmt | `src.spm.model` / `tgt.spm.model` (入出力で別) | `source_vocabulary.json` / `target_vocabulary.json` |
| Hy-MT3 | なし (GGUF に含む) | なし (GGUF に含む) |

Hy-MT3 は `model.bin` と `config.json` も持たず、両方向で共通の GGUF 1 ファイル (`HY_MT3_MODEL_FILE`) だけをピンして取得し、`models\hy-mt3` に置きます。推論は同梱の `llama-server.exe` が行います ([アーキテクチャの「翻訳エンジン」](architecture.md#翻訳エンジン))。

配置先へ `lokutrans-manifest.toml` を書き、アプリ側の固定版 (revision・SHA-256) が変わると、次にその方向を訳すときに取り直します (モデルは起動時には取得しません)。変換スクリプトの出力にはマニフェストが付かないので、固定版の自動取り直し対象外です。設定の「モデルを再取得」やトレイの「モデル」→「再取得」は手元変換も含めて上書きします。

FuguMT を自分で変換する場合 (quickmt は公開元が CTranslate2 形式で、Hy-MT3 は公開元が GGUF 形式で配っているものをそのまま取得するため、変換スクリプトの対象外です):

```powershell
uv run scripts/convert-models.py
```

[uv](https://docs.astral.sh/uv/) がスクリプト冒頭の依存 (版は固定) を専用の環境へ入れて実行します。事前の `pip install` は不要です ([Python スクリプトの依存](scripts.md#python-スクリプトの依存))。

ポータブルフォルダで実行すると `{exe}\data\models` へ出力します。通常時は製品版が読む `%LOCALAPPDATA%\lokutrans\models` です。`--output <フォルダ>` を付けると、その下の `en-ja` / `ja-en` へ出力します (既存のモデルを上書きしたくない検証用)。

debug ビルドのアプリは `%LOCALAPPDATA%\lokutrans-dev\models` を読みます ([開発ビルドと製品版](setup.md#開発ビルドと製品版))。変換したモデルを debug ビルドで使うときは、出力先を指定してください。

```powershell
uv run scripts/convert-models.py --output "$env:LOCALAPPDATA\lokutrans-dev\models"
```

変換結果は上記の `spec.rs` の SHA-256 とは一致しません。`spec.rs` の値は他者が公開した変換済みリポジトリのファイルのもので、このスクリプトは元の `staka/fugumt-*` から int8 で変換し直します。
