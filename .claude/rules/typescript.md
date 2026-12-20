---
paths:
  - "crates/lokutrans/ui/**/*.ts"
---

# TypeScript 規約

対象は `crates/lokutrans/ui/` の画面 (Vite + TypeScript)。コメントの文体は [comments.md](comments.md) の「文体」節 (常体・半角括弧・半角コロン・1 行 1 文は句点なし) に従う。

## 型

- `tsconfig.json` の厳格設定 (`strict` / `noUncheckedIndexedAccess` / `exactOptionalPropertyTypes` など) を緩めない
- `any`・非 null アサーション (`!`)・`@ts-ignore` / `@ts-expect-error` を使わない。外から来る値は `unknown` で受け、型を絞るか、境界 (`bridge.ts` の `connect`) 1 か所でだけ型を付ける
- バックエンドから届く状態の型は Rust の型から生成する (`ui/src/generated/`。手で編集しない)。画面が使うものを `state.ts` から再公開し、型を足すときは Rust 側へ `ts_rs::TS` の derive を付けて `cargo test -p lokutrans --features ts-export --bin lokutrans export_bindings` で書き出す (docs/dev/quality.md)。画面へ送る色・状況などの文字列は Rust 側で enum にし、`&'static str` にしない
- `enum` は使わず、文字列リテラルの union にする
- DOM の取得は `bridge.ts` の `element<T>(id)` を使う。`document.getElementById` を直接呼ばず、`as` で型を握りつぶさない
- `dataset` など index signature のプロパティは `dataset["name"]` で読む

## 描画

- UI は文言から状態を推測しない。色・無効化・表示切り替えは、届いた状態 (`tone`・`blocker`・フラグなど) だけで決める
- 状態はバックエンドが持つ。画面は届いた状態をそのまま描き、操作は `call` で送るだけにする。結果は次に届く状態で反映する
- 外部由来の文字列は `textContent` で入れる。`innerHTML`・`insertAdjacentHTML` は使わない (CSP の前提)
- 要素は `document.createElement` で作る。状態は進捗のたびに届くため、一覧は `syncChildren`、文言は `setText` (どちらも `bridge.ts`) で反映し、内容が同じ要素と文言を作り直さない (`replaceChildren` は選択肢のように内容が変わったときだけ描くものに使う)
- 複数の画面で使う処理は `bridge.ts` に置く。画面ごとに同じ関数を書き直さない

## 構成

- ページは翻訳ウィンドウの `index.html` 1 つで、左端のナビゲーションで切り替える画面ごとに 1 ファイルにする。外枠とテキストの画面は `main.ts`、ほかは `file.ts` / `history.ts` / `glossary.ts` / `settings.ts`
- 各画面のファイルは描画の関数 (`renderHistory` など) を `export` し、`main.ts` が届いた `ViewState` を振り分ける。`connect` と配色の反映 (`applyAppearance`) は `main.ts` だけで行う
- ファイルは次の順に並べる: 先頭の説明コメント → `import` → 定数 → 要素 (`ui`) → 描画 → 操作 (イベント登録) → `connect` (`main.ts` のみ)
- 100 行を超えるファイルは、`comments.md` と同じ形式のセクション区切りで論理ブロックを分ける (再公開だけの `state.ts` は除く)
- モジュールの値は `const` を基本にし、`let` は直前に描いた状態など必要なものに限る。`var` は使わない
- `==` / `!=` は使わず `===` / `!==` を使う。`null` との比較も同じ
- `console.*` を残さない
- 状態に依存する判定 (キー操作の振り分け・バックエンドの書き換えを反映するかなど) は、DOM と `call` に触れない関数として `main-logic.ts` のような別ファイルに切り出し、`test/*.test.ts` で `node --test` から確かめる。切り出したファイルからの import は `import type` だけにする (Node の型の除去で直接読み込むため)。描画と操作は `test/dom-harness.ts` の `installDom()` のあとに動的 `import` して確かめる (`test/history.test.ts` が見本)。画面が送る操作を足す・引数名を変えるときは `test/fixtures/ipc-messages.json` の見本も直す
- 規約のうち機械的に確かめられるもの (`any`・`!`・`enum`・`innerHTML`・`console.*`・`var`・`==`・`document.getElementById`・import の名前の並び) は `eslint.config.js` が検査する。`eslint-disable` で黙らせない

## import

- `verbatimModuleSyntax` のため、型だけの import は `import type` を使う
- 相対 import は拡張子 `.ts` まで書く (`"./bridge.ts"`。`generated/` からの再公開は型だけなので対象外)
- 並びは外部パッケージ → 相対パスの順で、グループの間に空行を 1 行入れる。相対パスは `import` と `import type` を分けて書いてよいが、同じモジュールの値と型は `import` → `import type` の順で続ける
- 名前の並びはアルファベット順にする
- `export` は他のファイルから使うものだけに付ける

## コメント

- ファイル先頭は `//` で、1 行目に責務、空行を挟んで設計上の前提 (状態の持ち方・操作の流れ) を書く
- ドキュメントコメントは次の「TSDoc」節に従う
- 自明な処理にはコメントを書かない。非自明な前提・エッジケース・WebView2 の挙動の根拠を書く

```ts
// 履歴の画面の描画と操作
//
// 状態はバックエンドが持ち、届いたものをそのまま描く

import { call, element, iconButton, textElement } from "./bridge.ts";
import type { HistoryRowView, HistoryView } from "./state.ts";

// ======================================================================
// 描画
// ======================================================================

/** 履歴の画面を描く */
export function renderHistory(state: HistoryView) {
  // ...
}
```

## TSDoc

`/** ... */` のドキュメントコメントは [TSDoc](https://tsdoc.org/) の記法で書く。対象は `export` する関数・型・定数・インターフェースと、状態の型の再公開 (`state.ts`)。非公開の関数・定数は、名前で足りなければ付ける。

- 要約は 1 行目に書く。文体は常体か体言止めで、1 行 1 文は句点を付けない (`comments.md` の「文体」節)
- 要約だけで足りる場合は `/** 要約 */` の 1 行形式にする。これを基本とする
- 次のいずれかに当たる場合は複数行にし、タグを使う
  - 引数の意味が名前と型から読み取れない (`@param`)
  - 戻り値に条件や意味がある (`@returns`)
  - 例外を投げる、またはページの組み立て誤りで止まる (`@throws`)
- タグの形式
  - `@param 名前 - 説明`: 名前の後ろに半角ハイフンを置く。型は書かない (TypeScript の型が正)
  - `@returns 説明`: 型は書かない。`void` には付けない
  - `@throws 説明`: 例外の型と条件を書く
  - `@remarks`: 要約に収まらない前提・経緯を書く。要約の後ろに空行を 1 行入れて置く
  - `@deprecated 代わりに使うもの`: 使わない予定のものに付ける。残す理由が無ければ消す
- 使うのは上記のタグだけにする。`@type`・`@typedef`・`@example` のコードは書かない (型は TypeScript が持つ)
- ジェネリクスの型引数は、意味が名前から分からない場合だけ `@typeParam T - 説明` で書く
- インターフェース・型のフィールドの説明は、フィールドの直前に `/** */` で書く
- 各節の間は空行 (`*` だけの行) を 1 行入れる
- 本文中の識別子はバッククォートで囲む (`` `window.lokutrans` `` など)。`{@link ...}` は使わない

```ts
/** バックエンドへ操作を送る */
export function call(command: string, args?: Record<string, unknown>) { /* ... */ }

/**
 * id から要素を引く
 *
 * @param id - 探す要素の id
 * @returns 見つかった要素。型 `T` は呼び出し側の指定を信じる
 * @throws 要素が無い場合。ページの組み立て誤りなので止める
 */
export function element<T extends HTMLElement>(id: string): T { /* ... */ }
```

## 書かないこと

- `any`・`!`・`innerHTML`・`console.*`・`var`・`==`
- 文言を調べて状態を判断する処理
- 他のファイルと同じ内容の関数の複製
- 句点付きの 1 行 1 文のコメント
- 型を重ねて書く `@param {string} id` や、名前を言い換えただけの `@param`・`@returns`
