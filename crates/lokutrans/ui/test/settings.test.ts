// `src/settings.ts` の描画と操作のテスト
//
// 項目の名前 (`data-toggle` / `data-document`) は `index.html` に書いてあり、`generated/` の型と食い違うと Rust 側が読めない
// ここでは両者の突き合わせと、描画・操作の送り先を確かめる

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { byId, fire, installDom, press } from "./dom-harness.ts";
import type { BundledDocument } from "../src/generated/BundledDocument.ts";
import type { HotkeySlot, SettingsView, SettingToggle, ViewState } from "../src/state.ts";

const dom = installDom();
const { renderSettings } = await import("../src/settings.ts");

/** 型に載っているすべての項目 (足し忘れは型検査で落ちる) */
const ALL_TOGGLES: Record<SettingToggle, true> = {
  startOnLogin: true,
  startHidden: true,
  notifyHidden: true,
  notifyTranslationText: true,
  recordHistory: true,
  checkUpdatesOnStart: true,
  resident: true,
};
const ALL_DOCUMENTS: Record<BundledDocument, true> = { "user-docs": true, license: true, "third-party-notices": true };

const settings = (overrides: Partial<SettingsView> = {}): SettingsView => ({
  footer: { tone: "note", text: "準備できました" },
  toggles: [
    { toggle: "startOnLogin", enabled: true },
    { toggle: "notifyHidden", enabled: false },
  ],
  direction: "en-ja",
  directionOptions: [
    { value: "en-ja", label: "英語→日本語", description: "英日の説明" },
    { value: "ja-en", label: "日本語→英語", description: null },
  ],
  colorScheme: "dark",
  colorSchemeOptions: [
    { value: "dark", label: "ダーク", description: null },
    { value: "light", label: "ライト", description: null },
  ],
  fontSize: "medium",
  fontSizeOptions: [
    { value: "small", label: "小", description: null },
    { value: "medium", label: "中", description: null },
    { value: "large", label: "大", description: null },
  ],
  model: "fugumt",
  modelOptions: [
    { value: "fugumt", label: "FuguMT", description: "標準" },
    { value: "quickmt", label: "quickmt", description: null },
  ],
  modelBlocker: null,
  fetching: false,
  canRefreshModels: true,
  checkpoints: [],
  checkpointsLoading: false,
  checkpointBlocker: null,
  hotkeys: [
    { slot: "translate", label: "クリップボード翻訳", keys: "Ctrl+Alt+T" },
    { slot: "open", label: "ウィンドウを開く", keys: "Ctrl+Alt+O" },
  ],
  capturing: null,
  update: { tone: "note", text: "未確認", detail: null, busy: false, available: null },
  applyBlocker: null,
  appName: "Lokutrans",
  version: "1.0.0",
  documents: [
    { document: "user-docs", available: true },
    { document: "license", available: false },
    { document: "third-party-notices", available: true },
  ],
  modelLicenses: [
    {
      license: { link: "cc-by-sa", label: "CC BY-SA 4.0" },
      repos: [{ link: "fugumt-en-ja", label: "FuguMT 英日" }],
    },
  ],
  ...overrides,
});

/** 設定画面が読む項目だけを持つ状態 (ほかの項目は使わない) */
const state = (view: SettingsView | null, overrides: Partial<ViewState> = {}): ViewState =>
  ({
    settings: view,
    beamSize: 4,
    beamBlocker: null,
    beamOptions: [
      { value: 4, label: "4", description: null },
      { value: 6, label: "6", description: null },
    ],
    ...overrides,
  }) as unknown as ViewState;

const toggle = (name: SettingToggle) =>
  dom.document.querySelector<HTMLInputElement>(`input[data-toggle="${name}"]`) ?? assert.fail(`${name} がありません`);

describe("index.html と generated/ の型", () => {
  it("data-toggle はすべて SettingToggle の値で、型の値はすべて置いてある", () => {
    const names = [...dom.document.querySelectorAll<HTMLElement>("input[data-toggle]")].map(
      (input) => input.dataset["toggle"],
    );
    assert.deepEqual([...names].sort(), Object.keys(ALL_TOGGLES).sort());
  });

  it("data-document はすべて BundledDocument の値で、型の値はすべて置いてある", () => {
    const names = [...dom.document.querySelectorAll<HTMLElement>("button[data-document]")].map(
      (button) => button.dataset["document"],
    );
    assert.deepEqual([...names].sort(), Object.keys(ALL_DOCUMENTS).sort());
  });
});

describe("renderSettings", () => {
  it("項目のオン・オフを反映し、通知がオフなら訳文の項目を押せなくする", () => {
    renderSettings(state(settings()));
    assert.equal(toggle("startOnLogin").checked, true);
    assert.equal(toggle("resident").checked, false);
    assert.equal(toggle("notifyTranslationText").disabled, true);
    renderSettings(state(settings({ toggles: [{ toggle: "notifyHidden", enabled: true }] })));
    assert.equal(toggle("notifyTranslationText").disabled, false);
  });

  it("選択肢を作り、選んでいる値の説明を出す", () => {
    renderSettings(state(settings()));
    assert.equal(byId<HTMLSelectElement>(dom, "direction").value, "en-ja");
    assert.equal(byId(dom, "direction-description").textContent, "英日の説明");
    assert.equal(byId<HTMLSelectElement>(dom, "beam").value, "4");
    assert.equal(byId<HTMLSelectElement>(dom, "font-size").options.length, 3);
  });

  it("変えられない理由があれば、選択欄を無効にして理由を出す", () => {
    renderSettings(state(settings({ modelBlocker: "取得中です" }), { beamBlocker: "翻訳中です" }));
    assert.equal(byId<HTMLSelectElement>(dom, "settings-model").disabled, true);
    assert.equal(byId(dom, "model-description").textContent, "取得中です");
    assert.equal(byId<HTMLSelectElement>(dom, "beam").disabled, true);
    assert.equal(byId(dom, "beam-description").textContent, "翻訳中です");
  });

  it("取得中は更新ボタンの代わりに中止ボタンを出す", () => {
    renderSettings(state(settings({ fetching: true })));
    assert.equal(byId(dom, "refresh-models").hidden, true);
    assert.equal(byId(dom, "cancel-fetch").hidden, false);
    renderSettings(state(settings({ canRefreshModels: false })));
    assert.equal(byId(dom, "refresh-models").hidden, false);
    assert.equal(byId<HTMLButtonElement>(dom, "refresh-models").disabled, true);
  });

  it("途中経過の一覧を描き、消せない理由があれば削除を無効にする", () => {
    const checkpoints = [{ name: "a.docx", detail: "40%", input: "C:/in/a.docx", path: "C:/cp/a.json" }];
    renderSettings(state(settings({ checkpoints })));
    assert.equal(byId(dom, "checkpoints").children.length, 1);
    assert.equal(byId(dom, "checkpoints").hidden, false);
    assert.equal(byId(dom, "checkpoints-empty").hidden, true);
    assert.equal(byId<HTMLButtonElement>(dom, "remove-all-checkpoints").disabled, false);
    renderSettings(state(settings({ checkpoints, checkpointBlocker: "翻訳中です" })));
    assert.equal(byId(dom, "checkpoints").querySelector("button")?.disabled, true);
    assert.equal(byId<HTMLButtonElement>(dom, "remove-all-checkpoints").disabled, true);
    renderSettings(state(settings()));
    assert.equal(byId(dom, "checkpoints-empty").hidden, false);
    assert.equal(byId(dom, "remove-all-checkpoints").hidden, true);
  });

  it("ホットキーはキーごとの枠に分け、入力待ちの枠だけ表示を変える", () => {
    renderSettings(state(settings()));
    const first = byId(dom, "hotkeys").children[0];
    assert.deepEqual(
      [...(first?.querySelectorAll(".key-cap") ?? [])].map((key) => key.textContent),
      ["Ctrl", "Alt", "T"],
    );
    renderSettings(state(settings({ capturing: "open" })));
    const second = byId(dom, "hotkeys").children[1];
    assert.equal(second?.querySelector(".key-caps")?.textContent, "キーを押してください…");
    assert.equal(second.querySelector("button")?.textContent, "取り消す");
  });

  it("更新の状態と、適用できる版があるときだけ適用ボタンを出す", () => {
    renderSettings(state(settings()));
    assert.equal(byId(dom, "update-status").dataset["tone"], "note");
    assert.equal(byId(dom, "apply-update").hidden, true);
    assert.equal(byId(dom, "update-detail").hidden, true);
    renderSettings(
      state(
        settings({
          update: { tone: "ok", text: "新しい版があります", detail: "詳細", busy: false, available: "1.1.0" },
          applyBlocker: "翻訳中です",
        }),
      ),
    );
    const apply = byId<HTMLButtonElement>(dom, "apply-update");
    assert.equal(apply.hidden, false);
    assert.equal(apply.disabled, true);
    assert.equal(apply.title, "翻訳中です");
    assert.equal(byId(dom, "update-detail").textContent, "詳細");
  });

  it("同梱していない文書のボタンは無効にし、理由を出す", () => {
    renderSettings(state(settings()));
    const license = dom.document.querySelector<HTMLButtonElement>('button[data-document="license"]');
    assert.equal(license?.disabled, true);
    assert.match(license.title, /同梱されていません/);
    const docs = dom.document.querySelector<HTMLButtonElement>('button[data-document="user-docs"]');
    assert.equal(docs?.disabled, false);
  });

  it("モデルのライセンスのリンクは初回だけ作る", () => {
    renderSettings(state(settings()));
    renderSettings(state(settings()));
    assert.equal(byId(dom, "model-licenses").querySelectorAll("button.hyperlink").length, 2);
  });

  it("開いていなければ何も描かず、キー入力待ちの印だけを下ろす", () => {
    renderSettings(state(null));
    assert.equal(byId(dom, "app-name").textContent, "Lokutrans");
  });
});

describe("操作", () => {
  it("項目と選択欄の変更は、選んだ値を送る", () => {
    renderSettings(state(settings()));
    dom.sent.length = 0;
    const input = toggle("resident");
    input.checked = true;
    fire(dom, input, "change");
    const choose = (id: string, value: string) => {
      const select = byId<HTMLSelectElement>(dom, id);
      select.value = value;
      fire(dom, select, "change");
    };
    choose("direction", "ja-en");
    choose("color-scheme", "light");
    choose("font-size", "large");
    choose("settings-model", "quickmt");
    choose("beam", "6");
    assert.deepEqual(dom.sent, [
      { cmd: "set_toggle", toggle: "resident", enabled: true },
      { cmd: "set_direction", mode: "ja-en" },
      { cmd: "set_color_scheme", scheme: "light" },
      { cmd: "set_font_size", size: "large" },
      { cmd: "set_model", model: "quickmt" },
      { cmd: "set_beam_size", beamSize: 6 },
    ]);
  });

  it("各ボタンは対応する操作を送る", () => {
    renderSettings(state(settings({ canRefreshModels: true, fetching: false })));
    dom.sent.length = 0;
    for (const id of [
      "refresh-models",
      "cancel-fetch",
      "refresh-checkpoints",
      "remove-all-checkpoints",
      "reset-hotkeys",
      "check-update",
      "apply-update",
    ]) {
      byId<HTMLButtonElement>(dom, id).click();
    }
    dom.document.querySelector<HTMLButtonElement>('button[data-document="user-docs"]')?.click();
    byId(dom, "model-licenses").querySelectorAll<HTMLButtonElement>("button.hyperlink")[1]?.click();
    assert.deepEqual(dom.sent, [
      { cmd: "refresh_models" },
      { cmd: "cancel_fetch" },
      { cmd: "refresh_checkpoints" },
      { cmd: "remove_all_checkpoints" },
      { cmd: "reset_hotkeys" },
      { cmd: "check_update" },
      { cmd: "apply_update" },
      { cmd: "open_document", document: "user-docs" },
      { cmd: "open_link", link: "fugumt-en-ja" },
    ]);
  });

  it("途中経過を読んでいる間は、無いことにせず読み込み中と出す", () => {
    const empty = () => document.getElementById("checkpoints-empty")?.textContent;
    renderSettings(state(settings({ checkpoints: [], checkpointsLoading: true })));
    assert.equal(empty(), "途中経過を読み込んでいます…");
    renderSettings(state(settings({ checkpoints: [], checkpointsLoading: false })));
    assert.equal(empty(), "残っている途中経過はありません");
  });

  it("ホットキーの変更・取り消しと途中経過の削除は、対象を添えて送る", () => {
    const checkpoints = [{ name: "a.docx", detail: "40%", input: null, path: "C:/cp/a.json" }];
    renderSettings(state(settings({ checkpoints })));
    dom.sent.length = 0;
    byId(dom, "hotkeys").children[1]?.querySelector("button")?.click();
    byId(dom, "checkpoints").querySelector("button")?.click();
    renderSettings(state(settings({ capturing: "open" })));
    byId(dom, "hotkeys").children[1]?.querySelector("button")?.click();
    assert.deepEqual(dom.sent, [
      { cmd: "start_hotkey_capture", slot: "open" },
      { cmd: "remove_checkpoint", path: "C:/cp/a.json" },
      { cmd: "cancel_hotkey_capture" },
    ]);
  });

  it("キー入力待ちの間は押されたキーを割り当てる (Esc は取り消し、修飾キーだけは無視)", () => {
    const slot: HotkeySlot = "translate";
    renderSettings(state(settings({ capturing: null })));
    dom.sent.length = 0;
    assert.equal(press(dom, dom.window as unknown as EventTarget, { code: "KeyT", ctrlKey: true }), false);
    assert.deepEqual(dom.sent, []);

    renderSettings(state(settings({ capturing: slot })));
    assert.equal(press(dom, dom.window as unknown as EventTarget, { code: "KeyT", ctrlKey: true, altKey: true }), true);
    press(dom, dom.window as unknown as EventTarget, { code: "ControlLeft", ctrlKey: true });
    press(dom, dom.window as unknown as EventTarget, { code: "Escape" });
    assert.deepEqual(dom.sent, [
      { cmd: "assign_hotkey", slot: "translate", keys: "Ctrl+Alt+KeyT" },
      { cmd: "cancel_hotkey_capture" },
    ]);
  });
});

describe("描き直し", () => {
  it("途中経過とホットキーの行は、進み具合や入力待ちが変わっても作り直さない", () => {
    const checkpoint = { name: "a.docx", detail: "40%", input: null, path: "C:/cp/a.json" };
    renderSettings(state(settings({ checkpoints: [checkpoint] })));
    const remove = byId(dom, "checkpoints").querySelector("button");
    const change = byId(dom, "hotkeys").children[1]?.querySelector("button");
    change?.focus();
    renderSettings(state(settings({ checkpoints: [{ ...checkpoint, detail: "60%" }], capturing: "open" })));
    assert.equal(byId(dom, "checkpoints").querySelector("button"), remove);
    assert.equal(byId(dom, "checkpoints").querySelector(".checkpoint-detail")?.textContent, "60%");
    assert.equal(byId(dom, "hotkeys").children[1]?.querySelector("button"), change);
    assert.equal(dom.document.activeElement, change);
    assert.equal(change?.textContent, "取り消す");
    renderSettings(state(settings()));
    assert.equal(change.textContent, "変更");
    assert.equal(byId(dom, "hotkeys").children[1]?.querySelectorAll(".key-cap").length, 3);
  });
});
