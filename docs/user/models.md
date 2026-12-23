# 翻訳モデル

## モデルの選択

「テキスト」の画面右上の「モデル」、または設定の「モデル」の「翻訳モデル」で、翻訳に使うモデルを選びます。どちらも同じ設定です。英日・日英で同じモデルを使います。既定は FuguMT です。

| モデル | 特徴 | 取得する容量 | ライセンス |
| --- | --- | --- | --- |
| FuguMT | 軽く、メモリが少ない | 英日約 120 MB、日英約 230 MB | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| quickmt | FuguMT より訳が正確。メモリは FuguMT の約 3 倍 | 英日・日英とも約 390 MB | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| Hy-MT3 | 訳抜けと誤訳が最も少なく、PDF のような長い文書に向く。英語・日本語を含む 30 言語を訳せる。翻訳は FuguMT の約 6 倍遅い | 英日・日英で共通の約 1.3 GB | [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) |

- 切り替えると、読み込んでいたモデルをメモリから外し、次に訳すときに選んだモデルを読み込みます。そのモデルを取得していない方向は、初めて訳すときに取得します
- 訳している途中で切り替えると、その翻訳を取り消します。モデルの再取得・ファイルの翻訳・アプリの更新の最中は切り替えられません
- 取得したモデルは、切り替えても消しません。前のモデルに戻しても取り直しません

### Hy-MT3

Hy-MT3 は翻訳用の大規模言語モデルです。アプリに同梱した llama.cpp の `llama-server.exe` (インストール先の `bin\llama\`) を別のプロセスとして起動し、同じ PC の中だけで通信して訳します。

- 文ではなく行 (段落) ごとに、前後の文脈ごと訳します。長い段落は読点・カンマで分けて訳し、区切りの無い長い部分は一定の長さ (空白があればその位置) で分けて訳します
- アプリを起動して初めて訳すときと、モデルを切り替えたあとは、llama-server.exe の起動に数秒かかります
- 通信は `127.0.0.1` だけで待ち受け、起動ごとに作る鍵が無い依頼は断ります。アプリが異常終了しても、`llama-server.exe` は Windows が止めます
- 常駐 OFF のときは、訳し終えるたびに `llama-server.exe` を止めてメモリを空けます

### Hy-MT3 で訳せる言語

Hy-MT3 を選んでいるときは、次の 30 言語のどの組でも訳せます。FuguMT と quickmt は英語と日本語だけです。

日本語・英語・中国語 (簡体字)・中国語 (繁体字)・韓国語・フランス語・ドイツ語・スペイン語・ポルトガル語・イタリア語・ロシア語・アラビア語・ヒンディー語・インドネシア語・ベトナム語・タイ語・トルコ語・オランダ語・ポーランド語・ウクライナ語・マレー語・フィリピノ語・チェコ語・スウェーデン語・デンマーク語・フィンランド語・ノルウェー語・ギリシャ語・ハンガリー語・ヘブライ語

- 「テキスト」の上端で訳す元と訳し先を選びます。訳す元の「自動判定」は、原文の言語をこの 30 言語から推定します (仮名があれば日本語)。訳し先の「自動」は、日本語なら英語、それ以外は日本語です
- 訳す元を「自動判定」にして訳し先だけを選ぶと、どの言語の原文もその言語へ訳します。原文が訳し先と同じ言語のときは、訳し先を自動にします
- ファイルの翻訳と設定の「翻訳方向」では、自動・英→日・日→英に加えて「自動 → 各言語」を選べます
- マレー語の原文はインドネシア語と推定されることがあります。中国語の簡体字と繁体字は、どちらか一方にしか無い字で見分けます。推定を外したくないときは訳す元を選んでください
- 漢字だけの文は、日本語では使わない字 (「们」「這」など) があれば中国語として訳します。無ければ、全体が日本語か中国語のときは全体の方向に従い、ほかの言語のときは中国語として訳します。入力全体が漢字だけのときは中国語と推定し、日本語では使わない字が無ければ「不確か」と出します
- Hy-MT3 から FuguMT か quickmt へ切り替えると、英語・日本語以外を含む翻訳方向は自動に戻します

## 取得

初めてその方向を訳すときに、Hugging Face から選んでいるモデル (FuguMT と quickmt は CTranslate2 形式、Hy-MT3 は GGUF 形式) を取得し、[データの場所](data.md) のモデルの配置先へ保存します。必要な容量は [モデルの選択](#モデルの選択) の表のとおりです。

- 取得中は翻訳ウィンドウにパーセントと容量を表示します
- 空き容量が足りない (取得する容量に加えて 64 MiB の余裕が必要)、または空きを確認できないときは書き込み前に止めます
- 通信が途切れたときや内容が一致しないときは、間をおいて自動で取り直します (1 ファイルにつき最初の取得を含めて 3 回まで)
- 中断は設定またはトレイの「モデル」→「取得を中止」です。途中で切れても「再取得」で続きから再開します
- 取得中に翻訳を取り消す (訳し直す・モデルを切り替える場合を含む) と、取得も中止します。次にそのモデルで訳すときに、続きから取得します
- 接続と無通信はタイムアウトします
- 取得後の推論はオフラインです

常駐 ON のときは、読み込んだ方向をメモリに残します。方向を切り替えても外さないため、日英と英日を行き来しても読み込み直しません。モデルは読み込み時に int8 へ量子化して CPU で推論するため、保存形式よりメモリを使いません。推論には性能コア (P コア) の物理コア数だけスレッドを使います。コア数が少ない CPU でも、4 スレッド (論理コアが 4 つ未満ならその数) は使います。省電力コアや SMT の論理コアは、使うと遅くなるため使いません。

性能コアの物理コアが 8 つ以上ある CPU では、ファイルの翻訳中だけモデルを 2 つに複製し、スレッドを半分ずつ割り当てて並列に訳します。複製のあいだは常駐メモリがモデル 1 つ分ほど増えます。ファイルの翻訳が終わって 5 秒ほど経つと、モデルを 1 つに読み直してメモリを戻します。その前にテキストを訳すと、最初の 1 回だけ読み直しで 1 秒ほど待ちます。コアが少ない CPU では複製しません。

## 固定版と再取得

Hugging Face から取る版は git コミット SHA をアプリに固定し、配置先へ `lokutrans-manifest.toml` を書きます。推論に必要な `model.bin` / `config.json` / SentencePiece / 語彙ファイル (Hy-MT3 は GGUF ファイル 1 つ) はサイズと SHA-256 も固定し、取得中に宣言サイズを超えた応答は打ち切ります。

アプリの更新で固定版が変わると、次にそのモデルを使うときに取り直します。トレイの「モデル」→「再取得」または設定の「モデルを再取得」で、選んでいるモデルの今の固定版を強制的に取り直せます。

| モデル | 方向 | 既定の取得元 | 固定 revision | 配置 |
| --- | --- | --- | --- | --- |
| FuguMT | 英 → 日 | [`jkawamoto/fugumt-en-ja-ct2`](https://huggingface.co/jkawamoto/fugumt-en-ja-ct2) | `5bdad25200fcf251bbf019a6ee613002df52869b` | `models\en-ja` |
| FuguMT | 日 → 英 | [`shift-ykurami/fugumt-ja-en-ct2-f32`](https://huggingface.co/shift-ykurami/fugumt-ja-en-ct2-f32) | `89a4c3f002b243dec93f31775092d3be31b5a224` | `models\ja-en` |
| quickmt | 英 → 日 | [`quickmt/quickmt-en-ja`](https://huggingface.co/quickmt/quickmt-en-ja) | `c09e98b8438a239a8210060114cea19c426c0559` | `models\quickmt\en-ja` |
| quickmt | 日 → 英 | [`quickmt/quickmt-ja-en`](https://huggingface.co/quickmt/quickmt-ja-en) | `e9ae594ff322d95254d730867c6166b25fd2c704` | `models\quickmt\ja-en` |
| Hy-MT3 | 30 言語のすべての組 | [`tencent/Hy-MT3-1.8B-GGUF`](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF) (`Hy-MT3-1.8B-Q4_K_M.gguf`) | `02969629feae5b30a9c084179517a5de188f8862` | `models\hy-mt3` |

## 取得元とライセンス

モデルはアプリに含まれません。利用は各モデルのライセンスに従ってください。

- **FuguMT** — 元モデルは [staka/fugumt-en-ja](https://huggingface.co/staka/fugumt-en-ja) と [staka/fugumt-ja-en](https://huggingface.co/staka/fugumt-ja-en) です。ライセンスは [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) です
- **quickmt** — [quickmt/quickmt-en-ja](https://huggingface.co/quickmt/quickmt-en-ja) と [quickmt/quickmt-ja-en](https://huggingface.co/quickmt/quickmt-ja-en) を、公開元が CTranslate2 形式にしたものをそのまま取得します。ライセンスは [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) です
- **Hy-MT3** — Tencent の [tencent/Hy-MT3-1.8B](https://huggingface.co/tencent/Hy-MT3-1.8B) を、公開元が 4 bit に量子化した GGUF ([tencent/Hy-MT3-1.8B-GGUF](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF)) をそのまま取得します。ライセンスは [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) です。推論に使う llama.cpp (MIT License) はアプリに同梱し、ライセンスは `THIRD_PARTY_NOTICES` にあります
