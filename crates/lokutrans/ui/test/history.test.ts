// `src/history.ts` の描画と操作のテスト
//
// happy-dom に `index.html` を読み込んで描き、クリックで送られる操作を確かめる

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { byId, fire, installDom } from "./dom-harness.ts";
import type { HistoryView } from "../src/state.ts";

const dom = installDom();
const { renderHistory } = await import("../src/history.ts");

const view = (overrides: Partial<HistoryView> = {}): HistoryView => ({
  countLabel: "2/80",
  hint: "履歴を残しています",
  emptyLabel: "履歴はありません",
  blocked: null,
  message: null,
  entries: [
    { direction: "英→日", age: "たった今", input: "Hello", output: "こんにちは", key: "k1" },
    { direction: "日→英", age: "3分前", input: "猫", output: "cat", key: "k2" },
  ],
  ...overrides,
});

describe("renderHistory", () => {
  it("届いた一覧を行として描き、件数と説明を出す", () => {
    renderHistory(view());
    assert.equal(byId(dom, "history-count").textContent, "2/80");
    assert.equal(byId(dom, "history-list").children.length, 2);
    assert.equal(byId(dom, "history-empty").hidden, true);
    assert.equal(byId<HTMLButtonElement>(dom, "history-clear").disabled, false);
  });

  it("空の一覧では空の文言を出し、消去と検索を無効にする", () => {
    renderHistory(view({ entries: [] }));
    assert.equal(byId(dom, "history-list").children.length, 0);
    assert.equal(byId(dom, "history-empty").hidden, false);
    assert.equal(byId(dom, "history-empty-label").textContent, "履歴はありません");
    assert.equal(byId<HTMLButtonElement>(dom, "history-clear").disabled, true);
    assert.equal(byId<HTMLInputElement>(dom, "history-filter").disabled, true);
  });

  it("警告とメッセージは届いたときだけ出す", () => {
    renderHistory(view({ blocked: "保存できません", message: "失敗しました" }));
    assert.equal(byId(dom, "history-banner").hidden, false);
    assert.equal(byId(dom, "history-banner").textContent, "保存できません");
    assert.equal(byId(dom, "history-message").hidden, false);
    renderHistory(view());
    assert.equal(byId(dom, "history-banner").hidden, true);
    assert.equal(byId(dom, "history-message").hidden, true);
  });

  it("外部由来の文字列は HTML として解釈しない", () => {
    renderHistory(
      view({ entries: [{ direction: "英→日", age: "今", input: "<img src=x>", output: "<b>b</b>", key: "k" }] }),
    );
    const list = byId(dom, "history-list");
    assert.equal(list.querySelector("img"), null);
    assert.equal(list.querySelector("b"), null);
    assert.equal(list.querySelector(".history-input")?.textContent, "<img src=x>");
  });
});

describe("操作", () => {
  it("行・戻すボタン・消すボタンは、位置と識別キーを添えて送る", () => {
    renderHistory(view());
    dom.sent.length = 0;
    const second = byId(dom, "history-list").children[1];
    second?.querySelector<HTMLElement>(".history-body")?.click();
    const buttons = second?.querySelectorAll<HTMLElement>(".icon-button");
    buttons?.[0]?.click();
    buttons?.[1]?.click();
    assert.deepEqual(dom.sent, [
      { cmd: "restore_history", index: 1, key: "k2" },
      { cmd: "restore_history", index: 1, key: "k2" },
      { cmd: "remove_history", index: 1, key: "k2" },
    ]);
  });

  it("検索で絞っても、送る位置は絞る前のものにする", () => {
    renderHistory(view());
    const filter = byId<HTMLInputElement>(dom, "history-filter");
    filter.value = "cat";
    fire(dom, filter, "input");
    const list = byId(dom, "history-list");
    assert.equal(list.children.length, 1);
    dom.sent.length = 0;
    list.querySelector<HTMLElement>(".history-body")?.click();
    assert.deepEqual(dom.sent, [{ cmd: "restore_history", index: 1, key: "k2" }]);
  });

  it("一致が無ければ専用の文言を出す", () => {
    renderHistory(view());
    const filter = byId<HTMLInputElement>(dom, "history-filter");
    filter.value = "zzz";
    fire(dom, filter, "input");
    assert.equal(byId(dom, "history-empty-label").textContent, "一致する履歴はありません");
  });

  it("すべて消すボタンは clear_history を送る", () => {
    renderHistory(view());
    dom.sent.length = 0;
    byId<HTMLButtonElement>(dom, "history-clear").click();
    assert.deepEqual(dom.sent, [{ cmd: "clear_history" }]);
  });
});

describe("描き直し", () => {
  it("内容が同じ行は作り直さず、経過時間と送る位置だけを更新する", () => {
    byId<HTMLInputElement>(dom, "history-filter").value = "";
    const initial = view();
    renderHistory(initial);
    const list = byId(dom, "history-list");
    const first = list.children[0];
    const button = first?.querySelector<HTMLElement>(".history-body");
    button?.focus();
    const added = { direction: "英→日", age: "たった今", input: "new", output: "新", key: "k0" };
    renderHistory(view({ entries: [added, ...initial.entries.map((entry) => ({ ...entry, age: "5分前" }))] }));
    assert.equal(list.children[1], first);
    assert.equal(dom.document.activeElement, button);
    assert.equal(first?.querySelector(".history-age")?.textContent, "5分前");
    dom.sent.length = 0;
    button?.click();
    assert.deepEqual(dom.sent, [{ cmd: "restore_history", index: 1, key: "k1" }]);
  });

  it("同じ内容の行が重なっても、件数どおりに描く", () => {
    const entry = { direction: "英→日", age: "今", input: "a", output: "あ", key: "k" };
    renderHistory(view({ entries: [entry, entry] }));
    renderHistory(view({ entries: [entry, entry] }));
    assert.equal(byId(dom, "history-list").children.length, 2);
  });
});
