// `src/file-logic.ts` の判定のテスト
//
// Node の型の除去で `.ts` を直接読み込み、`node --test` で実行する

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  canCancel,
  canTranslate,
  outputDirTone,
  pickMoreLabel,
  popoverPosition,
  resultKind,
  resumeNoteText,
} from "../src/file-logic.ts";
import type { FileView } from "../src/state.ts";

describe("outputDirTone", () => {
  it("未選択は警告、選んだ先が無ければ異常、それ以外は通常", () => {
    assert.equal(outputDirTone({ path: null, missing: false }), "warn");
    assert.equal(outputDirTone({ path: null, missing: true }), "warn");
    assert.equal(outputDirTone({ path: "C:\\out", missing: true }), "error");
    assert.equal(outputDirTone({ path: "C:\\out", missing: false }), "normal");
  });
});

describe("pickMoreLabel", () => {
  it("結果が出ていれば選び直し、無ければ追加の文言にする", () => {
    assert.equal(pickMoreLabel(true).text, "ファイルを選び直す…");
    assert.equal(pickMoreLabel(false).text, "ファイルを追加…");
  });
});

describe("canTranslate / canCancel", () => {
  const action = (enabled: boolean) => ({ mainAction: { enabled } }) as Pick<FileView, "mainAction">;
  const phase = (value: FileView["phase"]) => ({ phase: value });

  it("状態が届いていなければどちらもできない", () => {
    assert.equal(canTranslate(null), false);
    assert.equal(canCancel(null), false);
  });

  it("主ボタンが押せるときだけ翻訳を始める", () => {
    assert.equal(canTranslate(action(true)), true);
    assert.equal(canTranslate(action(false)), false);
  });

  it("訳している途中だけ取り消せる", () => {
    assert.equal(canCancel(phase("running")), true);
    assert.equal(canCancel(phase("idle")), false);
    assert.equal(canCancel(phase("cancelling")), false);
  });
});

describe("resultKind", () => {
  it("完了・失敗はその状態で描き、それ以外は文言があるときだけ出す", () => {
    assert.equal(resultKind({ state: "done", text: null }), "done");
    assert.equal(resultKind({ state: "failed", text: null }), "failed");
    assert.equal(resultKind({ state: "cancelled", text: "取り消しました" }), "caption");
    assert.equal(resultKind({ state: "cancelled", text: null }), "none");
  });
});

describe("resumeNoteText", () => {
  it("名前があれば先頭に付ける", () => {
    assert.equal(resumeNoteText("a.pdf", "続きから再開"), "a.pdf: 続きから再開");
    assert.equal(resumeNoteText(null, "続きから再開"), "続きから再開");
  });
});

describe("popoverPosition", () => {
  const viewport = { width: 800, height: 600 };
  const pop = { width: 300, height: 100 };

  it("案内の右端に揃えて下に出す", () => {
    assert.deepEqual(popoverPosition({ top: 100, bottom: 120, right: 500 }, pop, viewport), { left: 200, top: 126 });
  });

  it("画面の左右の内側へ収める", () => {
    assert.equal(popoverPosition({ top: 0, bottom: 20, right: 100 }, pop, viewport).left, 8);
    assert.equal(popoverPosition({ top: 0, bottom: 20, right: 900 }, pop, viewport).left, 492);
  });

  it("下に収まらなければ上に出し、上にも収まらなければ上端に寄せる", () => {
    assert.equal(popoverPosition({ top: 500, bottom: 520, right: 500 }, pop, viewport).top, 394);
    assert.equal(popoverPosition({ top: 50, bottom: 580, right: 500 }, pop, viewport).top, 8);
  });
});
