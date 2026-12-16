// `src/file.ts` の描画と操作のテスト
//
// 押せるか・見せるかは届いた状態だけで決まること、操作が `generated/` の型に沿った引数で送られることを確かめる

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { byId, fire, installDom } from "./dom-harness.ts";
import { action, fileView as view } from "./views.ts";
import type { FileView } from "../src/state.ts";

const dom = installDom();
const { cancelFiles, renderFile, translateFiles } = await import("../src/file.ts");

const row = (name: string, overrides: Partial<FileView["rows"][number]> = {}): FileView["rows"][number] => ({
  name,
  path: `C:/in/${name}`,
  removable: true,
  state: "waiting",
  stateLabel: "待機中",
  sizeWarning: null,
  ...overrides,
});

const doneResult = (): FileView["results"][number] => ({
  name: "a.txt",
  state: "done",
  text: "完了",
  outputs: [{ name: "a.ja.txt", path: "C:/out/a.ja.txt" }],
  warnings: ["一部を訳せませんでした"],
  resumeNote: null,
});

describe("renderFile", () => {
  it("ファイルが無ければ空の案内を出し、一覧を隠す", () => {
    renderFile(view());
    assert.equal(byId(dom, "drop-empty").hidden, false);
    assert.equal(byId(dom, "file-list-block").hidden, true);
    assert.equal(byId(dom, "drop-zone").classList.contains("empty"), true);
  });

  it("選んだファイルを行として描き、外せる行にだけ外すボタンを付ける", () => {
    renderFile(
      view({
        rows: [row("a.txt"), row("b.txt", { removable: false, state: "translating", stateLabel: "翻訳中" })],
        commonDir: "C:/in",
      }),
    );
    const list = byId(dom, "file-list");
    assert.equal(list.children.length, 2);
    assert.equal(list.children[0]?.querySelector(".icon-button")?.getAttribute("aria-label"), "a.txt を一覧から外す");
    assert.equal(list.children[1]?.querySelector(".icon-button"), null);
    assert.equal(list.children[1].querySelector<HTMLElement>(".file-state")?.dataset["state"], "translating");
    assert.equal(byId(dom, "common-dir").hidden, false);
    assert.equal(byId(dom, "file-list-block").hidden, false);
  });

  it("サイズの警告があれば印を付ける", () => {
    renderFile(view({ rows: [row("big.pdf", { sizeWarning: "大きいです" })] }));
    const tag = byId(dom, "file-list").querySelector<HTMLElement>(".tag.warn");
    assert.equal(tag?.textContent, "サイズ大");
    assert.equal(tag.title, "大きいです");
  });

  it("訳している間は設定と選択を無効にし、進行と取り消しを出す", () => {
    renderFile(
      view({
        phase: "running",
        rows: [row("a.txt")],
        progress: { label: "1/2", percent: 40 },
        mainAction: action({ enabled: false, disabledReason: "翻訳中です" }),
      }),
    );
    assert.equal(byId<HTMLSelectElement>(dom, "file-layout").disabled, true);
    assert.equal(byId<HTMLButtonElement>(dom, "pick-files").disabled, true);
    assert.equal(byId(dom, "file-progress").hidden, false);
    assert.equal(byId(dom, "file-progress-percent").textContent, "40%");
    assert.equal(byId(dom, "file-progress-bar").style.width, "40%");
    assert.equal(byId(dom, "cancel-files").hidden, false);
    assert.equal(byId<HTMLButtonElement>(dom, "cancel-files").disabled, false);
    assert.equal(byId(dom, "file-spinner").hidden, false);
    const translate = byId<HTMLButtonElement>(dom, "translate-files");
    assert.equal(translate.disabled, true);
    assert.equal(translate.title, "翻訳中です");
  });

  it("取り消し中は取り消しボタンを押せなくする", () => {
    renderFile(view({ phase: "cancelling", rows: [row("a.txt")] }));
    assert.equal(byId<HTMLButtonElement>(dom, "cancel-files").disabled, true);
  });

  it("待機に戻れば進行と取り消しを隠す", () => {
    renderFile(view({ rows: [row("a.txt")], canClear: true }));
    assert.equal(byId(dom, "file-progress").hidden, true);
    assert.equal(byId(dom, "cancel-files").hidden, true);
    assert.equal(byId<HTMLButtonElement>(dom, "clear-files").disabled, false);
    assert.equal(byId<HTMLSelectElement>(dom, "file-layout").disabled, false);
  });

  it("選択肢を作り、選んでいる値の説明をツールチップへ出す", () => {
    renderFile(view());
    const direction = byId<HTMLSelectElement>(dom, "file-direction");
    assert.equal(direction.options.length, 2);
    assert.equal(direction.value, "en-ja");
    assert.equal(direction.title, "英日");
  });

  it("保存先の指定があるときだけ、フォルダの行を出して状態の色を付ける", () => {
    renderFile(view());
    assert.equal(byId(dom, "output-dir-row").hidden, true);
    renderFile(view({ outputDir: { path: null, missing: false } }));
    assert.equal(byId(dom, "output-dir-row").hidden, false);
    assert.equal(byId(dom, "output-dir").textContent, "未選択");
    assert.equal(byId(dom, "output-dir").dataset["tone"], "warn");
    renderFile(view({ outputDir: { path: "C:/out", missing: true } }));
    assert.equal(byId(dom, "output-dir").dataset["tone"], "error");
  });

  it("保存先の表は、置けないときは理由だけを出す", () => {
    const rows = [
      {
        input: { name: "a.txt", path: "C:/in/a.txt" },
        outputs: [{ name: "a.ja.txt", path: "C:/in/a.ja.txt" }],
        folder: "C:/in",
      },
    ];
    renderFile(view({ rows: [row("a.txt")], plan: { caption: "保存先", blocked: null, rows, note: "注記" } }));
    assert.equal(byId(dom, "plan").hidden, false);
    assert.equal(byId(dom, "plan-table").hidden, false);
    assert.equal(byId(dom, "plan-rows").children.length, 1);
    assert.equal(byId(dom, "plan-note").hidden, false);
    renderFile(
      view({ rows: [row("a.txt")], plan: { caption: "保存先", blocked: "保存先がありません", rows, note: null } }),
    );
    assert.equal(byId(dom, "plan-table").hidden, true);
    assert.equal(byId(dom, "plan-blocked").textContent, "保存先がありません");
    renderFile(view());
    assert.equal(byId(dom, "plan").hidden, true);
  });

  it("結果は、成功・失敗・注記で見せ方を変える", () => {
    renderFile(
      view({
        rows: [row("a.txt")],
        results: [
          doneResult(),
          {
            name: "b.txt",
            state: "failed",
            text: "読めません",
            outputs: [],
            warnings: [],
            resumeNote: "続きから訳せます",
          },
          { name: null, state: "cancelled", text: "取り消しました", outputs: [], warnings: [], resumeNote: null },
          { name: null, state: "cancelled", text: null, outputs: [], warnings: [], resumeNote: null },
        ],
      }),
    );
    const results = byId(dom, "file-results");
    assert.equal(results.hidden, false);
    assert.equal(results.querySelectorAll(".result-card").length, 1);
    assert.equal(results.querySelectorAll(".output-row").length, 1);
    assert.equal(results.querySelectorAll(".info-bar[data-tone=warn]").length, 1);
    assert.equal(results.querySelectorAll(".info-bar[data-tone=error]").length, 1);
    const captions = [...results.querySelectorAll(".caption-text")].map((node) => node.textContent);
    assert.deepEqual(captions, ["b.txt: 続きから訳せます", "取り消しました"]);
  });

  it("進捗が届いても、内容が同じ要素は作り直さずフォーカスと文言を保つ", () => {
    const state = (percent: number, stateLabel: string) =>
      view({
        phase: "running",
        rows: [row("a.txt", { removable: false, stateLabel })],
        plan: {
          caption: "保存先",
          blocked: null,
          rows: [{ input: { name: "a.txt", path: "C:/in/a.txt" }, outputs: [], folder: null }],
          note: null,
        },
        progress: { label: "1/2", percent },
        results: [doneResult()],
      });
    renderFile(state(10, "待機中"));
    const list = byId(dom, "file-list");
    const item = list.children[0];
    const name = item?.querySelector(".file-name")?.firstChild;
    const planRow = byId(dom, "plan-rows").children[0];
    const label = byId(dom, "file-progress-label").firstChild;
    const open = byId(dom, "file-results").querySelector<HTMLElement>(".output-row .icon-button");
    open?.focus();

    renderFile(state(20, "翻訳中"));
    assert.equal(list.children[0], item);
    assert.equal(item?.querySelector(".file-name")?.firstChild, name);
    assert.equal(item?.querySelector(".file-state")?.textContent, "翻訳中");
    assert.equal(byId(dom, "plan-rows").children[0], planRow);
    assert.equal(byId(dom, "file-progress-label").firstChild, label);
    assert.equal(dom.document.activeElement, open);
  });

  it("行が外れて位置が詰まったら、外すボタンは新しい位置を送る", () => {
    renderFile(view({ rows: [row("a.txt"), row("b.txt")] }));
    renderFile(view({ rows: [row("b.txt")] }));
    dom.sent.length = 0;
    const list = byId(dom, "file-list");
    assert.equal(list.children.length, 1);
    list.querySelector<HTMLElement>(".icon-button")?.click();
    assert.deepEqual(dom.sent, [{ cmd: "remove_file", index: 0, path: "C:/in/b.txt" }]);
  });

  it("外部由来の文字列は HTML として解釈しない", () => {
    renderFile(view({ rows: [row("<img src=x>.txt")] }));
    assert.equal(byId(dom, "file-list").querySelector("img"), null);
  });

  it("最初からやり直す操作は届いたときだけ出す", () => {
    renderFile(view({ freshAction: action({ label: "最初から", enabled: false, disabledReason: "なし" }) }));
    const fresh = byId<HTMLButtonElement>(dom, "translate-fresh");
    assert.equal(fresh.hidden, false);
    assert.equal(fresh.textContent, "最初から");
    assert.equal(fresh.disabled, true);
    renderFile(view());
    assert.equal(fresh.hidden, true);
  });
});

describe("操作", () => {
  it("各ボタンは対応する操作を送る", () => {
    renderFile(view({ rows: [row("a.txt")], freshAction: action() }));
    dom.sent.length = 0;
    for (const id of [
      "pick-empty",
      "pick-more",
      "pick-files",
      "clear-files",
      "cancel-files",
      "translate-files",
      "translate-fresh",
      "pick-output-dir",
    ]) {
      const button = byId<HTMLButtonElement>(dom, id);
      button.disabled = false;
      button.click();
    }
    assert.deepEqual(dom.sent, [
      { cmd: "pick_files" },
      { cmd: "pick_files" },
      { cmd: "pick_files" },
      { cmd: "clear_files" },
      { cmd: "cancel_file_translate" },
      { cmd: "translate_files", fresh: false },
      { cmd: "translate_files", fresh: true },
      { cmd: "pick_output_dir" },
    ]);
  });

  it("選択欄の変更は選んだ値を送る", () => {
    renderFile(view());
    dom.sent.length = 0;
    const direction = byId<HTMLSelectElement>(dom, "file-direction");
    direction.value = "ja-en";
    fire(dom, direction, "change");
    const layout = byId<HTMLSelectElement>(dom, "file-layout");
    layout.value = "side-by-side";
    fire(dom, layout, "change");
    const output = byId<HTMLSelectElement>(dom, "file-output");
    output.value = "ask";
    fire(dom, output, "change");
    assert.deepEqual(dom.sent, [
      { cmd: "set_direction", mode: "ja-en" },
      { cmd: "set_file_layout", layout: "side-by-side" },
      { cmd: "set_file_output", output: "ask" },
    ]);
  });

  it("外すボタンは位置とパスを、保存したファイルのボタンはパスを送る", () => {
    renderFile(view({ rows: [row("a.txt"), row("b.txt")], results: [doneResult()] }));
    dom.sent.length = 0;
    byId(dom, "file-list").children[1]?.querySelector<HTMLElement>(".icon-button")?.click();
    const buttons = byId(dom, "file-results").querySelectorAll<HTMLElement>(".output-row .icon-button");
    buttons[0]?.click();
    buttons[1]?.click();
    assert.deepEqual(dom.sent, [
      { cmd: "remove_file", index: 1, path: "C:/in/b.txt" },
      { cmd: "open_output", path: "C:/out/a.ja.txt" },
      { cmd: "reveal_output", path: "C:/out/a.ja.txt" },
    ]);
  });

  it("翻訳と取り消しのショートカットは、押せるときだけ送る", () => {
    renderFile(view({ rows: [row("a.txt")], mainAction: action({ enabled: false }) }));
    dom.sent.length = 0;
    translateFiles();
    assert.equal(cancelFiles(), false);
    assert.deepEqual(dom.sent, []);

    renderFile(view({ rows: [row("a.txt")] }));
    translateFiles();
    renderFile(view({ phase: "running", rows: [row("a.txt")] }));
    assert.equal(cancelFiles(), true);
    assert.deepEqual(dom.sent, [{ cmd: "translate_files", fresh: false }, { cmd: "cancel_file_translate" }]);
  });
});
