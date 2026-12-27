// `src/main.ts` (外枠とテキストの画面) の描画と操作のテスト
//
// 状態の受け口 (`window.lokutrans.receive`) へ状態を渡して描き、キー操作とクリックで送られる操作を確かめる

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";

import { byId, fire, installDom, press } from "./dom-harness.ts";
import type { KeyInit } from "./dom-harness.ts";
import { fileView } from "./views.ts";
import type { ViewState } from "../src/state.ts";

const dom = installDom();
await import("../src/main.ts");

const view = (overrides: Partial<ViewState> = {}): ViewState => ({
  theme: "dark",
  fontScale: 1,
  workspace: "text",
  status: { text: "準備完了", tone: "ok" },
  banners: [],
  fetchPercent: null,
  languages: {
    sourceOptions: [
      { value: "auto", label: "自動", description: null },
      { value: "en", label: "英語", description: null },
      { value: "ja", label: "日本語", description: null },
    ],
    source: "auto",
    targetOptions: [
      { value: "en", label: "英語", description: null },
      { value: "ja", label: "日本語", description: null },
    ],
    target: "ja",
  },
  input: null,
  inputRev: 0,
  output: null,
  outputRev: 0,
  truncated: 0,
  glossaryMissed: 0,
  changedLiterals: 0,
  detectionHint: null,
  lengthHint: null,
  translating: false,
  textBlocker: null,
  engineAvailable: true,
  beamSize: 4,
  beamBlocker: null,
  beamOptions: [{ value: 4, label: "4", description: null }],
  model: "fugumt",
  modelOptions: [
    { value: "fugumt", label: "FuguMT", description: null },
    { value: "quickmt", label: "quickmt", description: null },
  ],
  modelBlocker: null,
  footerHint: "Ctrl+Enter で翻訳",
  copyCount: 0,
  fileRunning: false,
  file: null,
  history: null,
  glossary: null,
  settings: null,
  ...overrides,
});

/** `document` へキーを押し、既定の動作を止められたかを返す */
const key = (init: KeyInit) => press(dom, dom.document, init);

describe("起動", () => {
  it("読み込み完了を送り、状態の受け口を置く", () => {
    assert.deepEqual(dom.sent, [{ cmd: "ready" }]);
  });
});

describe("render", () => {
  it("配色と文字サイズをページへ反映する", () => {
    dom.receive(view({ theme: "light", fontScale: 1.25 }));
    assert.equal(dom.document.documentElement.dataset["theme"], "light");
    assert.equal(dom.document.documentElement.style.getPropertyValue("--font-scale"), "1.25");
  });

  it("開いている画面だけを表示し、処理中の画面に印を付ける", () => {
    dom.receive(view({ workspace: "file", translating: true }));
    assert.equal(byId(dom, "page-file").hidden, false);
    assert.equal(byId(dom, "page-text").hidden, true);
    const items = [...dom.document.querySelectorAll<HTMLElement>(".rail-item")];
    const active = items.filter((item) => item.classList.contains("active")).map((item) => item.dataset["page"]);
    assert.deepEqual(active, ["file"]);
    assert.equal(items.find((item) => item.dataset["page"] === "text")?.classList.contains("busy"), true);
    assert.equal(items.find((item) => item.dataset["page"] === "file")?.getAttribute("aria-current"), "page");
  });

  it("ファイルの画面を開いていなくても、訳している途中の印を付ける", () => {
    dom.receive(view({ fileRunning: true }));
    assert.equal(dom.document.querySelectorAll('.rail-item.busy[data-page="file"]').length, 1);
    dom.receive(view());
    assert.equal(dom.document.querySelectorAll('.rail-item.busy[data-page="file"]').length, 0);
  });

  it("上端の注意書きとモデル取得の進み具合を描く", () => {
    dom.receive(view({ banners: [{ tone: "error", text: "失敗しました" }], fetchPercent: 30 }));
    assert.equal(byId(dom, "banners").querySelector(".info-bar")?.getAttribute("data-tone"), "error");
    assert.equal(byId(dom, "fetch").hidden, false);
    assert.equal((byId(dom, "fetch").firstElementChild as HTMLElement).style.width, "30%");
    dom.receive(view());
    assert.equal(byId(dom, "banners").children.length, 0);
    assert.equal(byId(dom, "fetch").hidden, true);
  });

  it("入力欄と出力欄は、書き換え回数が進んだときだけ上書きする", () => {
    dom.receive(view({ input: "Hello", inputRev: 1, output: "こんにちは", outputRev: 1 }));
    const input = byId<HTMLTextAreaElement>(dom, "input");
    assert.equal(input.value, "Hello");
    assert.equal(byId<HTMLTextAreaElement>(dom, "output").value, "こんにちは");
    input.value = "Hello, world";
    dom.receive(view({ input: "Hello", inputRev: 1, output: null, outputRev: 1 }));
    assert.equal(input.value, "Hello, world");
    assert.equal(byId<HTMLTextAreaElement>(dom, "output").value, "こんにちは");
    assert.equal(byId(dom, "output-count").textContent, "5 文字");
  });

  it("翻訳できない理由があれば、翻訳ボタンを無効にして理由を出す", () => {
    dom.receive(view({ textBlocker: "モデルがありません" }));
    const translate = byId<HTMLButtonElement>(dom, "translate");
    assert.equal(translate.disabled, true);
    assert.equal(translate.title, "モデルがありません");
    dom.receive(view({ engineAvailable: false }));
    assert.equal(translate.disabled, true);
    dom.receive(view());
    assert.equal(translate.disabled, false);
  });

  it("翻訳中は取り消しを出し、入れ替えと消去を押せなくする", () => {
    dom.receive(view({ translating: true }));
    assert.equal(byId(dom, "cancel").hidden, false);
    assert.equal(byId<HTMLButtonElement>(dom, "swap").disabled, true);
    assert.equal(byId<HTMLButtonElement>(dom, "clear").disabled, true);
    assert.equal(byId(dom, "output").classList.contains("pending"), true);
  });

  it("切れている可能性の件数に合わせて文言を変える", () => {
    dom.receive(view({ truncated: 1 }));
    assert.match(byId(dom, "truncated").textContent, /^長い文や段落の後半/);
    dom.receive(view({ truncated: 3 }));
    assert.match(byId(dom, "truncated").textContent, /3 件/);
    dom.receive(view());
    assert.equal(byId(dom, "truncated").textContent, "");
  });

  it("用語集を適用できなかった文の件数を出す", () => {
    dom.receive(view({ glossaryMissed: 2 }));
    assert.match(byId(dom, "glossary-missed").textContent, /^2 文は用語集/);
    dom.receive(view());
    assert.equal(byId(dom, "glossary-missed").textContent, "");
  });

  it("URL が変わった可能性のある文の数を出し、無ければ消す", () => {
    dom.receive(view({ changedLiterals: 1 }));
    assert.match(byId(dom, "changed-literals").textContent, /^1 文は URL/);
    dom.receive(view());
    assert.equal(byId(dom, "changed-literals").textContent, "");
  });

  it("コピー回数が増えたときだけ「コピー済み」を出す", () => {
    dom.receive(view({ copyCount: 1 }));
    assert.equal(byId(dom, "copy-label").textContent, "コピー済み");
    assert.equal(byId(dom, "copy").classList.contains("done"), true);
  });

  it("ステータスと案内を描く", () => {
    dom.receive(view({ status: { text: "取得中", tone: "busy" }, footerHint: "案内" }));
    assert.equal(byId(dom, "status").dataset["tone"], "busy");
    assert.equal(byId(dom, "status-text").textContent, "取得中");
    assert.equal(byId(dom, "hint").textContent, "案内");
  });
});

describe("操作", () => {
  it("ナビゲーションは開く画面の名前を送る", () => {
    dom.receive(view());
    dom.sent.length = 0;
    dom.document.querySelector<HTMLElement>('.rail-item[data-page="history"]')?.click();
    assert.deepEqual(dom.sent, [{ cmd: "set_workspace", mode: "history" }]);
  });

  it("翻訳は入力欄の最新の文字列を送る", () => {
    dom.receive(view());
    byId<HTMLTextAreaElement>(dom, "input").value = "Good morning";
    dom.sent.length = 0;
    byId<HTMLButtonElement>(dom, "translate").click();
    assert.deepEqual(dom.sent, [{ cmd: "translate", text: "Good morning" }]);
  });

  it("翻訳できないときは、ボタンでもキーでも送らない", async () => {
    dom.receive(view({ textBlocker: "モデルがありません" }));
    dom.sent.length = 0;
    byId<HTMLButtonElement>(dom, "translate").click();
    key({ key: "Enter", ctrlKey: true });
    await sleep(200);
    assert.deepEqual(dom.sent, []);
  });

  it("打鍵が止まってから入力欄を送り、入力欄を読む操作の前に送り切る", async () => {
    dom.receive(view());
    const input = byId<HTMLTextAreaElement>(dom, "input");
    dom.sent.length = 0;
    input.value = "abc";
    fire(dom, input, "input");
    assert.equal(byId(dom, "input-count").textContent, "3 文字");
    assert.deepEqual(dom.sent, []);
    await sleep(250);
    assert.deepEqual(dom.sent, [{ cmd: "set_input", text: "abc", inputRev: 1 }]);

    dom.sent.length = 0;
    input.value = "abcd";
    fire(dom, input, "input");
    byId<HTMLButtonElement>(dom, "swap").click();
    assert.deepEqual(dom.sent, [{ cmd: "set_input", text: "abcd", inputRev: 1 }, { cmd: "swap_sides" }]);
    await sleep(250);
    assert.equal(dom.sent.length, 2);
  });

  it("入力すると、状態が届かなくても消去ボタンを押せる", async () => {
    dom.receive(view({ input: "", inputRev: 2, output: "", outputRev: 2 }));
    const clear = byId<HTMLButtonElement>(dom, "clear");
    const input = byId<HTMLTextAreaElement>(dom, "input");
    assert.equal(clear.disabled, true);
    input.value = "a";
    fire(dom, input, "input");
    assert.equal(clear.disabled, false);
    input.value = "";
    fire(dom, input, "input");
    assert.equal(clear.disabled, true);
    // 入力欄の送信待ちを次のテストへ残さない
    await sleep(250);
  });

  it("各ボタンと選択欄は対応する操作を送る", () => {
    dom.receive(view({ input: "x", inputRev: 5, output: "y", outputRev: 5, translating: false }));
    dom.sent.length = 0;
    for (const id of ["clear", "paste", "copy", "swap"]) {
      byId<HTMLButtonElement>(dom, id).click();
    }
    byId<HTMLButtonElement>(dom, "cancel").click();
    const target = byId<HTMLSelectElement>(dom, "target");
    target.value = "en";
    fire(dom, target, "change");
    const model = byId<HTMLSelectElement>(dom, "model");
    model.value = "quickmt";
    fire(dom, model, "change");
    assert.deepEqual(dom.sent, [
      { cmd: "clear_panes" },
      { cmd: "paste_input" },
      { cmd: "copy_output" },
      { cmd: "swap_sides" },
      { cmd: "cancel_translate" },
      { cmd: "set_languages", source: "auto", target: "en" },
      { cmd: "set_model", model: "quickmt" },
    ]);
  });
});

describe("キー操作", () => {
  it("テキストの画面: Ctrl+Enter で翻訳、翻訳中の Esc で取り消し、Ctrl+Shift+C でコピー", () => {
    dom.receive(view({ input: "Hi", inputRev: 9 }));
    dom.sent.length = 0;
    assert.equal(key({ key: "Enter", ctrlKey: true }), true);
    assert.equal(key({ key: "Escape" }), false);
    dom.receive(view({ translating: true }));
    assert.equal(key({ key: "Escape" }), true);
    assert.equal(key({ key: "C", code: "KeyC", ctrlKey: true, shiftKey: true }), true);
    assert.deepEqual(dom.sent, [{ cmd: "translate", text: "Hi" }, { cmd: "cancel_translate" }, { cmd: "copy_output" }]);
  });

  it("ファイルの画面: Ctrl+Enter で翻訳、訳している間の Esc で取り消す", () => {
    dom.receive(view({ workspace: "file", file: fileView() }));
    dom.sent.length = 0;
    assert.equal(key({ key: "Enter", ctrlKey: true }), true);
    assert.equal(key({ key: "Escape" }), false);
    dom.receive(view({ workspace: "file", file: fileView({ phase: "running" }) }));
    assert.equal(key({ key: "Escape" }), true);
    assert.deepEqual(dom.sent, [{ cmd: "translate_files", fresh: false }, { cmd: "cancel_file_translate" }]);
  });

  it("IME の変換中や、ほかの画面では何もしない", () => {
    dom.receive(view());
    dom.sent.length = 0;
    assert.equal(key({ key: "Enter", ctrlKey: true, isComposing: true }), false);
    dom.receive(view({ workspace: "history" }));
    assert.equal(key({ key: "Enter", ctrlKey: true }), false);
    assert.deepEqual(dom.sent, []);
  });
});
