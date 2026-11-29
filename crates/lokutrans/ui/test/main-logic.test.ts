// `src/main-logic.ts` の判定のテスト
//
// Node の型の除去で `.ts` を直接読み込み、`node --test` で実行する

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { keyAction, pendingInput, pendingOutput } from "../src/main-logic.ts";
import type { KeyInput } from "../src/main-logic.ts";
import type { WorkspaceMode } from "../src/state.ts";

// ======================================================================
// 補助
// ======================================================================

/** 修飾キーなしで押したキー */
function press(key: string, overrides: Partial<KeyInput> = {}): KeyInput {
  return { altKey: false, code: "", ctrlKey: false, isComposing: false, key, shiftKey: false, ...overrides };
}

const CTRL_ENTER = press("Enter", { ctrlKey: true });
const ESCAPE = press("Escape");
const CTRL_SHIFT_C = press("C", { code: "KeyC", ctrlKey: true, shiftKey: true });

function on(workspace: WorkspaceMode, translating = false) {
  return { translating, workspace };
}

// ======================================================================
// キー操作
// ======================================================================

describe("keyAction", () => {
  it("テキストの画面では Ctrl+Enter で翻訳する", () => {
    assert.equal(keyAction(on("text"), CTRL_ENTER), "translate");
    assert.equal(keyAction(on("text", true), CTRL_ENTER), "translate");
  });

  it("Ctrl+Enter に Shift・Alt が付いていれば何もしない", () => {
    assert.equal(keyAction(on("text"), press("Enter", { ctrlKey: true, shiftKey: true })), null);
    assert.equal(keyAction(on("text"), press("Enter", { altKey: true, ctrlKey: true })), null);
    assert.equal(keyAction(on("text"), press("Enter")), null);
  });

  it("テキストの画面の Escape は翻訳中だけ取り消す", () => {
    assert.equal(keyAction(on("text", true), ESCAPE), "cancelTranslate");
    assert.equal(keyAction(on("text", false), ESCAPE), null);
  });

  it("テキストの画面では Ctrl+Shift+C を物理キーで判定して訳文をコピーする", () => {
    assert.equal(keyAction(on("text"), CTRL_SHIFT_C), "copyOutput");
    // 配列により `key` が変わっても `code` で判定する
    assert.equal(keyAction(on("text"), press("Ç", { code: "KeyC", ctrlKey: true, shiftKey: true })), "copyOutput");
    assert.equal(keyAction(on("text"), press("c", { code: "KeyC", ctrlKey: true })), null);
    assert.equal(
      keyAction(on("text"), press("C", { altKey: true, code: "KeyC", ctrlKey: true, shiftKey: true })),
      null,
    );
  });

  it("ファイルの画面では Ctrl+Enter と Escape をファイル翻訳へ振り分ける", () => {
    assert.equal(keyAction(on("file"), CTRL_ENTER), "translateFiles");
    assert.equal(keyAction(on("file"), ESCAPE), "cancelFiles");
    // テキストの画面の操作は届かない
    assert.equal(keyAction(on("file", true), ESCAPE), "cancelFiles");
    assert.equal(keyAction(on("file"), CTRL_SHIFT_C), null);
  });

  it("ほかの画面ではキー操作を扱わない", () => {
    for (const workspace of ["history", "glossary", "settings"] as const) {
      for (const key of [CTRL_ENTER, ESCAPE, CTRL_SHIFT_C]) {
        assert.equal(keyAction(on(workspace, true), key), null, `${workspace} / ${key.key}`);
      }
    }
  });

  it("状態が届く前は何もしない", () => {
    for (const key of [CTRL_ENTER, ESCAPE, CTRL_SHIFT_C]) {
      assert.equal(keyAction(null, key), null);
    }
  });

  it("IME の変換中のキーは扱わない", () => {
    assert.equal(keyAction(on("text", true), press("Enter", { ctrlKey: true, isComposing: true })), null);
    assert.equal(keyAction(on("text", true), press("Escape", { isComposing: true })), null);
    assert.equal(keyAction(on("file"), press("Escape", { isComposing: true })), null);
  });
});

// ======================================================================
// 入力欄
// ======================================================================

describe("pendingInput", () => {
  it("書き換え回数が進んだときだけ反映する", () => {
    assert.deepEqual(pendingInput({ input: "abc", inputRev: 1 }, 0), { rev: 1, text: "abc" });
    assert.equal(pendingInput({ input: "abc", inputRev: 1 }, 1), null);
  });

  it("起動直後の最初の状態を反映する", () => {
    assert.deepEqual(pendingInput({ input: "", inputRev: 0 }, -1), { rev: 0, text: "" });
  });

  it("空文字への書き換え (クリア) も反映する", () => {
    assert.deepEqual(pendingInput({ input: "", inputRev: 5 }, 4), { rev: 5, text: "" });
  });

  it("回数が進んでも入力が届いていなければ反映せず、回数も進めない", () => {
    assert.equal(pendingInput({ input: null, inputRev: 3 }, 2), null);
    // 次に入力付きで届いた状態は反映する
    assert.deepEqual(pendingInput({ input: "x", inputRev: 3 }, 2), { rev: 3, text: "x" });
  });

  it("回数が同じなら入力が違っても上書きしない (利用者の打鍵を優先する)", () => {
    assert.equal(pendingInput({ input: "backend", inputRev: 7 }, 7), null);
  });
});

// ======================================================================
// 出力欄
// ======================================================================

describe("pendingOutput", () => {
  it("書き換え回数が進んだときだけ反映する", () => {
    assert.deepEqual(pendingOutput({ output: "abc", outputRev: 1 }, 0), { rev: 1, text: "abc" });
    assert.equal(pendingOutput({ output: "abc", outputRev: 1 }, 1), null);
  });

  it("空文字への書き換えも反映する", () => {
    assert.deepEqual(pendingOutput({ output: "", outputRev: 0 }, -1), { rev: 0, text: "" });
  });

  it("出力が届いていなければ反映しない", () => {
    assert.equal(pendingOutput({ output: null, outputRev: 3 }, 3), null);
    assert.equal(pendingOutput({ output: null, outputRev: 4 }, 3), null);
  });
});
