# モデル (開発時)

取得元と固定 revision は `crates/lokutrans/src/engine/models/spec.rs` にあり、系統 (`ModelFamily`) と方向ごとに定めています。`model.bin` に加え、`config.json`・SentencePiece・語彙ファイルのサイズ・SHA-256 もピンし、Hugging Face からの取得はピンしたファイルだけをサイズ上限付きで落とします。

| 系統 | SentencePiece | 語彙ファイル |
| :--- | :--- | :--- |
| FuguMT | `source.spm` / `target.spm` | `shared_vocabulary.json` |
| quickmt | `src.spm.model` / `tgt.spm.model` (入出力で別) | `source_vocabulary.json` / `target_vocabulary.json` |
| Hy-MT3 | なし (GGUF に含む) | なし (GGUF に含む) |

Hy-MT3 は `model.bin` と `config.json` も持たず、両方向で共通の GGUF 1 ファイル (`HY_MT3_MODEL_FILE`) だけをピンして取得し、`models\hy-mt3` に置きます。推論は同梱の `llama-server.exe` が行います ([アーキテクチャの「翻訳エンジン」](architecture.md#翻訳エンジン))。

配置先へ `lokutrans-manifest.toml` を書き、アプリ側の固定版 (revision・SHA-256) が変わると、次にその方向を訳すときに取り直します (モデルは起動時には取得しません)。

マニフェストが無く、`model.bin` が固定版と一致しない配置 (自前で変換したモデルなど) は手元配置として扱い、上書きせずにそのまま使います。必要ファイルがそろっていれば読み込み、FuguMT 系では単一の `spm.model` も受け付けます。固定版の自動取り直しの対象外ですが、設定の「モデルを再取得」やトレイの「モデル」→「再取得」は手元配置も上書きします。リポジトリには変換スクリプトを置いていません (CTranslate2 の `ct2-transformers-converter` などで用意します)。
