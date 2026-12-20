// `src/glossary.ts` の描画と操作のテスト
//
// 追加は入力欄の値をそのまま送り、足せたとき (`addedCount` が増えたとき) だけ入力欄を空にする

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { byId, fire, installDom } from "./dom-harness.ts";
import type { GlossaryView } from "../src/state.ts";

const dom = installDom();
const { renderGlossary } = await import("../src/glossary.ts");

const view = (overrides: Partial<GlossaryView> = {}): GlossaryView => ({
  countLabel: "2/500",
  full: false,
  blocked: null,
  message: null,
  languageOptions: [
    { value: "en", label: "英語", description: null },
    { value: "ja", label: "日本語", description: null },
  ],
  defaultSourceLanguage: "en",
  defaultTargetLanguage: "ja",
  wayOptions: [
    { value: "both", label: "両方向", description: null },
    { value: "one-way", label: "一方向", description: null },
  ],
  entries: [
    { source: "cat", target: "猫", key: "en-ja:both", scopeLabel: "英⇔日" },
    { source: "dog", target: "犬", key: "en-ja:both", scopeLabel: "英⇔日" },
  ],
  addedCount: 0,
  ...overrides,
});

describe("renderGlossary", () => {
  it("選択肢を初回だけ作り、既定の言語を選ぶ", () => {
    renderGlossary(view());
    const source = byId<HTMLSelectElement>(dom, "glossary-source-language");
    assert.equal(source.options.length, 2);
    assert.equal(source.value, "en");
    assert.equal(byId<HTMLSelectElement>(dom, "glossary-target-language").value, "ja");
    assert.equal(byId<HTMLSelectElement>(dom, "glossary-way").value, "both");
  });

  it("利用者が選んだ値は、次の状態が届いても戻さない", () => {
    renderGlossary(view());
    const way = byId<HTMLSelectElement>(dom, "glossary-way");
    way.value = "one-way";
    renderGlossary(view());
    assert.equal(way.value, "one-way");
  });

  it("上限に達していれば追加を無効にする", () => {
    renderGlossary(view({ full: true }));
    assert.equal(byId<HTMLButtonElement>(dom, "glossary-add").disabled, true);
    renderGlossary(view());
    assert.equal(byId<HTMLButtonElement>(dom, "glossary-add").disabled, false);
  });

  it("空の一覧と、検索で絞って空になった一覧で文言を分ける", () => {
    renderGlossary(view({ entries: [] }));
    assert.equal(byId(dom, "glossary-empty-label").textContent, "まだ用語はありません");
    assert.equal(byId<HTMLButtonElement>(dom, "glossary-filter").disabled, true);
    renderGlossary(view());
    const filter = byId<HTMLInputElement>(dom, "glossary-filter");
    filter.value = "zzz";
    fire(dom, filter, "input");
    assert.equal(byId(dom, "glossary-empty-label").textContent, "一致する用語はありません");
    assert.equal(byId(dom, "glossary-list").hidden, true);
    filter.value = "";
    fire(dom, filter, "input");
  });

  it("足せた回数が増えたときだけ入力欄を空にする", () => {
    const source = byId<HTMLInputElement>(dom, "glossary-source");
    const target = byId<HTMLInputElement>(dom, "glossary-target");
    renderGlossary(view({ addedCount: 3 }));
    source.value = "bird";
    target.value = "鳥";
    renderGlossary(view({ addedCount: 3 }));
    assert.equal(source.value, "bird");
    renderGlossary(view({ addedCount: 4 }));
    assert.equal(source.value, "");
    assert.equal(target.value, "");
  });
});

describe("操作", () => {
  it("追加は入力欄と選択欄の値をそのまま送る", () => {
    renderGlossary(view());
    byId<HTMLInputElement>(dom, "glossary-source").value = "bird";
    byId<HTMLInputElement>(dom, "glossary-target").value = "鳥";
    dom.sent.length = 0;
    fire(dom, byId(dom, "glossary-editor"), "submit");
    assert.deepEqual(dom.sent, [
      {
        cmd: "add_glossary",
        source: "bird",
        target: "鳥",
        sourceLanguage: "en",
        targetLanguage: "ja",
        way: "one-way",
      },
    ]);
  });

  it("上限に達しているときは送らない", () => {
    renderGlossary(view({ full: true }));
    dom.sent.length = 0;
    fire(dom, byId(dom, "glossary-editor"), "submit");
    assert.deepEqual(dom.sent, []);
  });

  it("消すボタンは位置・語句・組と向きを送る", () => {
    renderGlossary(view());
    dom.sent.length = 0;
    byId(dom, "glossary-list").children[1]?.querySelector<HTMLElement>(".icon-button")?.click();
    assert.deepEqual(dom.sent, [{ cmd: "remove_glossary", index: 1, source: "dog", key: "en-ja:both" }]);
  });
});

describe("描き直し", () => {
  it("内容が同じ行は作り直さず、送る位置だけを更新する", () => {
    byId<HTMLInputElement>(dom, "glossary-filter").value = "";
    const initial = view();
    renderGlossary(initial);
    const list = byId(dom, "glossary-list");
    const second = list.children[1];
    const button = second?.querySelector<HTMLElement>(".icon-button");
    button?.focus();
    renderGlossary(view({ entries: initial.entries.slice(1) }));
    assert.equal(list.children[0], second);
    assert.equal(dom.document.activeElement, button);
    dom.sent.length = 0;
    button?.click();
    assert.deepEqual(dom.sent, [{ cmd: "remove_glossary", index: 0, source: "dog", key: "en-ja:both" }]);
  });
});
