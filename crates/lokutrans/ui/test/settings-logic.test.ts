// `src/settings-logic.ts` の判定のテスト
//
// Node の型の除去で `.ts` を直接読み込み、`node --test` で実行する

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { applyUpdateTitle, captureAction, descriptionOf, notifyTextDisabled } from "../src/settings-logic.ts";
import type { CaptureKeyInput } from "../src/settings-logic.ts";

/** 修飾キーなしで押したキー */
function press(code: string, overrides: Partial<CaptureKeyInput> = {}): CaptureKeyInput {
  return { altKey: false, code, ctrlKey: false, metaKey: false, repeat: false, shiftKey: false, ...overrides };
}

describe("captureAction", () => {
  it("修飾キーを Ctrl・Alt・Shift・Win の順に code へつなぐ", () => {
    const all = press("KeyT", { altKey: true, ctrlKey: true, metaKey: true, shiftKey: true });
    assert.deepEqual(captureAction(all), { kind: "assign", keys: "Ctrl+Alt+Shift+Win+KeyT" });
    assert.deepEqual(captureAction(press("F5")), { kind: "assign", keys: "F5" });
  });

  it("修飾なしの Escape は取り消し、修飾付きは割り当てる", () => {
    assert.deepEqual(captureAction(press("Escape")), { kind: "cancel" });
    assert.deepEqual(captureAction(press("Escape", { ctrlKey: true })), { kind: "assign", keys: "Ctrl+Escape" });
  });

  it("修飾キーだけの押下と押しっぱなしは無視する", () => {
    assert.deepEqual(captureAction(press("ControlLeft", { ctrlKey: true })), { kind: "ignore" });
    assert.deepEqual(captureAction(press("MetaRight", { metaKey: true })), { kind: "ignore" });
    assert.deepEqual(captureAction(press("KeyT", { repeat: true })), { kind: "ignore" });
    assert.deepEqual(captureAction(press("Escape", { repeat: true })), { kind: "ignore" });
  });
});

describe("descriptionOf", () => {
  const options = [
    { value: "a", label: "A", description: "説明 A" },
    { value: "b", label: "B", description: "説明 B" },
  ];

  it("選んでいる値の説明を返す", () => {
    assert.equal(descriptionOf(options, "b"), "説明 B");
  });

  it("該当が無ければ空を返す", () => {
    assert.equal(descriptionOf(options, "c"), "");
  });
});

describe("notifyTextDisabled", () => {
  it("通知する設定がオンのときだけ押せる", () => {
    assert.equal(notifyTextDisabled({ toggles: [{ toggle: "notifyHidden", enabled: true }] }), false);
    assert.equal(notifyTextDisabled({ toggles: [{ toggle: "notifyHidden", enabled: false }] }), true);
    assert.equal(notifyTextDisabled({ toggles: [] }), true);
  });
});

describe("applyUpdateTitle", () => {
  const update = (available: string | null) => ({ available }) as Parameters<typeof applyUpdateTitle>[0]["update"];

  it("適用できる版が無ければ空にする", () => {
    assert.equal(applyUpdateTitle({ update: update(null), applyBlocker: "理由" }), "");
  });

  it("押せない理由があれば理由を、無ければ版の説明を出す", () => {
    assert.equal(applyUpdateTitle({ update: update("1.2.3"), applyBlocker: "翻訳中です" }), "翻訳中です");
    assert.match(applyUpdateTitle({ update: update("1.2.3"), applyBlocker: null }), /^v1\.2\.3 をダウンロードし/);
  });
});
