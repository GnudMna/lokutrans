// 設定画面の描画と操作
//
// 項目は 1 枚の画面に並べ、上端の見出しボタンで各節へ移る
// 値の変更は送るだけで、結果は次に届く状態で反映する
// 状態は翻訳やモデル取得の進捗でも届くため、内容が同じ行と文言は作り直さない (選択とフォーカスを保つ)
// ホットキーのキー入力待ちはバックエンドが持ち (待っている間はグローバルホットキーを止める)、
// 押されたキーは `KeyboardEvent.code` のまま送る。設定画面を離れるとバックエンドが待ちをやめる

import { call, element, fillOptions, setText, syncChildren, textElement } from "./bridge.ts";
import { applyUpdateTitle, captureAction, descriptionOf, notifyTextDisabled } from "./settings-logic.ts";
import type { HotkeySlot, SettingsView, SettingToggle, ViewState } from "./state.ts";

// ======================================================================
// 定数と要素
// ======================================================================

/** beam 幅を変えられるときの説明 */
const BEAM_NOTE = "広いほど訳が安定しやすい代わりに遅くなります。変更は次の翻訳から効きます";

/** 途中経過が無いときの表示 */
const NO_CHECKPOINTS = "残っている途中経過はありません";

/** 途中経過の一覧を読んでいる間の表示 */
const CHECKPOINTS_LOADING = "途中経過を読み込んでいます…";

/** 同梱していない文書のボタンに出す説明 */
const NOT_BUNDLED = "このビルドには同梱されていません (インストール版・ポータブル版に含まれます)";

const ui = {
  jumps: [...document.querySelectorAll<HTMLButtonElement>("button[data-jump]")].map(
    (button) => [button, element<HTMLElement>(button.dataset["jump"] ?? "")] as const,
  ),
  toggles: [...document.querySelectorAll<HTMLInputElement>("input[data-toggle]")],
  documents: [...document.querySelectorAll<HTMLButtonElement>("button[data-document]")],
  footer: element<HTMLParagraphElement>("settings-footer"),
  direction: element<HTMLSelectElement>("direction"),
  directionDescription: element<HTMLSpanElement>("direction-description"),
  colorScheme: element<HTMLSelectElement>("color-scheme"),
  fontSize: element<HTMLSelectElement>("font-size"),
  model: element<HTMLSelectElement>("settings-model"),
  modelDescription: element<HTMLSpanElement>("model-description"),
  beam: element<HTMLSelectElement>("beam"),
  beamDescription: element<HTMLSpanElement>("beam-description"),
  refreshModels: element<HTMLButtonElement>("refresh-models"),
  cancelFetch: element<HTMLButtonElement>("cancel-fetch"),
  refreshCheckpoints: element<HTMLButtonElement>("refresh-checkpoints"),
  removeAllCheckpoints: element<HTMLButtonElement>("remove-all-checkpoints"),
  checkpoints: element<HTMLDivElement>("checkpoints"),
  checkpointsEmpty: element<HTMLParagraphElement>("checkpoints-empty"),
  hotkeys: element<HTMLDivElement>("hotkeys"),
  resetHotkeys: element<HTMLButtonElement>("reset-hotkeys"),
  updateStatus: element<HTMLSpanElement>("update-status"),
  updateDetail: element<HTMLSpanElement>("update-detail"),
  checkUpdate: element<HTMLButtonElement>("check-update"),
  applyUpdate: element<HTMLButtonElement>("apply-update"),
  appName: element<HTMLSpanElement>("app-name"),
  aboutVersion: element<HTMLSpanElement>("about-version"),
  modelLicenses: element<HTMLSpanElement>("model-licenses"),
};

// ======================================================================
// 描画
// ======================================================================

/** キー入力を待っている枠。設定画面を開いていなければ `null` */
let capturing: HotkeySlot | null = null;

/** 途中経過の 1 行を作る。進み具合と削除の可否は `applyCheckpointState` が反映する */
function checkpointRow(entry: SettingsView["checkpoints"][number]): HTMLDivElement {
  const line = document.createElement("div");
  line.className = "setting";
  const text = document.createElement("span");
  text.className = "setting-text";
  text.append(
    textElement("span", "setting-title ellipsis", entry.name),
    textElement("span", "setting-desc checkpoint-detail", ""),
  );
  if (entry.input !== null) {
    const input = textElement("span", "setting-desc ellipsis", entry.input);
    input.title = entry.input;
    text.append(input);
  }
  const remove = document.createElement("button");
  remove.type = "button";
  remove.textContent = "削除";
  remove.addEventListener("click", () => {
    call("remove_checkpoint", { path: entry.path });
  });
  line.append(text, remove);
  return line;
}

/** 行を作り直さずに、進み具合と削除の可否を反映する */
function applyCheckpointState(
  line: Element | undefined,
  entry: SettingsView["checkpoints"][number],
  blocker: string | null,
) {
  const detail = line?.querySelector<HTMLElement>(".checkpoint-detail");
  if (detail) {
    setText(detail, entry.detail);
  }
  const remove = line?.querySelector("button");
  if (remove) {
    remove.title = blocker ?? "この途中経過を消します";
    remove.disabled = blocker !== null;
  }
}

/** ホットキーの 1 行を作る。キーの表示とボタンの文言は `applyHotkeyState` が反映する */
function hotkeyRow(row: SettingsView["hotkeys"][number]): HTMLDivElement {
  const line = document.createElement("div");
  line.className = "setting";
  const text = document.createElement("span");
  text.className = "setting-text";
  text.append(textElement("span", "setting-title", row.label));
  const keys = document.createElement("span");
  const change = document.createElement("button");
  change.type = "button";
  change.addEventListener("click", () => {
    if (capturing === row.slot) {
      call("cancel_hotkey_capture");
    } else {
      call("start_hotkey_capture", { slot: row.slot });
    }
  });
  line.append(text, keys, change);
  return line;
}

/** 行を作り直さずに、割り当てたキーと入力待ちの表示を反映する */
function applyHotkeyState(line: Element | undefined, row: SettingsView["hotkeys"][number]) {
  const keys = line?.querySelector<HTMLElement>(".setting-text + span");
  const change = line?.querySelector("button");
  if (!keys || !change) {
    return;
  }
  const waiting = capturing === row.slot;
  setText(change, waiting ? "取り消す" : "変更");
  const shown = waiting ? "" : row.keys;
  if (keys.dataset["keys"] === shown) {
    return;
  }
  keys.dataset["keys"] = shown;
  keys.className = waiting ? "key-caps waiting" : "key-caps";
  if (waiting) {
    keys.textContent = "キーを押してください…";
  } else {
    // `Ctrl+Alt+T` をキーごとの枠に分けて見せる
    keys.replaceChildren(...row.keys.split("+").map((key) => textElement("kbd", "key-cap", key)));
  }
}

/** 翻訳モデルのライセンスと配布元のリンクを作る */
function licenseLinks(view: SettingsView): HTMLSpanElement[] {
  return view.modelLicenses.map((group) => {
    const line = document.createElement("span");
    line.className = "link-line";
    for (const entry of [group.license, ...group.repos]) {
      const link = document.createElement("button");
      link.type = "button";
      link.className = "hyperlink";
      link.textContent = entry.label;
      link.title = "ブラウザで開きます";
      link.addEventListener("click", () => {
        call("open_link", { link: entry.link });
      });
      line.append(link);
    }
    return line;
  });
}

/** 項目のオン・オフと、選択肢の値を描く */
function renderValues(state: ViewState, view: SettingsView) {
  for (const input of ui.toggles) {
    const toggle = input.dataset["toggle"] as SettingToggle;
    input.checked = view.toggles.find((row) => row.toggle === toggle)?.enabled ?? false;
  }
  // 通知する設定に従う子の項目なので、親がオフなら押せない
  const notifyText = ui.toggles.find((input) => input.dataset["toggle"] === "notifyTranslationText");
  if (notifyText) {
    notifyText.disabled = notifyTextDisabled(view);
  }

  fillOptions(ui.direction, view.directionOptions, view.direction);
  setText(ui.directionDescription, descriptionOf(view.directionOptions, view.direction));
  fillOptions(ui.colorScheme, view.colorSchemeOptions, view.colorScheme);
  fillOptions(ui.fontSize, view.fontSizeOptions, view.fontSize);

  fillOptions(ui.model, view.modelOptions, view.model);
  ui.model.disabled = view.modelBlocker !== null;
  setText(ui.modelDescription, view.modelBlocker ?? descriptionOf(view.modelOptions, view.model));
  fillOptions(ui.beam, state.beamOptions, state.beamSize);
  ui.beam.disabled = state.beamBlocker !== null;
  setText(ui.beamDescription, state.beamBlocker ?? BEAM_NOTE);
  ui.refreshModels.hidden = view.fetching;
  ui.refreshModels.disabled = !view.canRefreshModels;
  ui.cancelFetch.hidden = !view.fetching;
}

/** 途中経過・ホットキー・更新・情報を描く */
function renderSections(view: SettingsView) {
  syncChildren(
    ui.checkpoints,
    view.checkpoints,
    (entry) => JSON.stringify([entry.path, entry.name, entry.input]),
    (entry) => [checkpointRow(entry)],
  );
  view.checkpoints.forEach((entry, index) => {
    applyCheckpointState(ui.checkpoints.children[index], entry, view.checkpointBlocker);
  });
  ui.checkpoints.hidden = view.checkpoints.length === 0;
  ui.checkpointsEmpty.hidden = view.checkpoints.length !== 0;
  setText(ui.checkpointsEmpty, view.checkpointsLoading ? CHECKPOINTS_LOADING : NO_CHECKPOINTS);
  ui.removeAllCheckpoints.hidden = view.checkpoints.length === 0;
  ui.removeAllCheckpoints.disabled = view.checkpointBlocker !== null;
  ui.removeAllCheckpoints.title = view.checkpointBlocker ?? "残っている途中経過をすべて消します";

  syncChildren(
    ui.hotkeys,
    view.hotkeys,
    (row) => JSON.stringify([row.slot, row.label]),
    (row) => [hotkeyRow(row)],
  );
  view.hotkeys.forEach((row, index) => {
    applyHotkeyState(ui.hotkeys.children[index], row);
  });

  ui.updateStatus.dataset["tone"] = view.update.tone;
  setText(ui.updateStatus, view.update.text);
  ui.updateDetail.hidden = view.update.detail === null;
  setText(ui.updateDetail, view.update.detail ?? "");
  ui.checkUpdate.disabled = view.update.busy;
  ui.applyUpdate.hidden = view.update.available === null;
  ui.applyUpdate.disabled = view.update.busy || view.applyBlocker !== null;
  ui.applyUpdate.title = applyUpdateTitle(view);

  setText(ui.appName, view.appName);
  setText(ui.aboutVersion, view.version);
  for (const button of ui.documents) {
    const available = view.documents.find((entry) => entry.document === button.dataset["document"])?.available;
    button.disabled = !available;
    if (!available) {
      button.title = NOT_BUNDLED;
    }
  }
  if (ui.modelLicenses.childElementCount === 0) {
    ui.modelLicenses.replaceChildren(...licenseLinks(view));
  }
}

/** 設定画面を描く。開いていなければキー入力待ちの印だけを下ろす */
export function renderSettings(state: ViewState) {
  const view = state.settings;
  capturing = view?.capturing ?? null;
  if (view === null) {
    return;
  }
  renderValues(state, view);
  renderSections(view);
  ui.footer.dataset["tone"] = view.footer.tone;
  setText(ui.footer, view.footer.text);
}

// ======================================================================
// 操作
// ======================================================================

/** 入力待ちの枠へ押されたキーを送る */
function captureKey(event: KeyboardEvent, slot: HotkeySlot) {
  event.preventDefault();
  event.stopPropagation();
  const action = captureAction(event);
  if (action.kind === "cancel") {
    call("cancel_hotkey_capture");
  } else if (action.kind === "assign") {
    call("assign_hotkey", { slot, keys: action.keys });
  }
}

for (const [button, section] of ui.jumps) {
  button.addEventListener("click", () => {
    section.scrollIntoView({ block: "start", behavior: "smooth" });
  });
}
for (const input of ui.toggles) {
  input.addEventListener("change", () => {
    call("set_toggle", { toggle: input.dataset["toggle"] as SettingToggle, enabled: input.checked });
  });
}
for (const button of ui.documents) {
  button.addEventListener("click", () => {
    call("open_document", { document: button.dataset["document"] });
  });
}
ui.direction.addEventListener("change", () => {
  call("set_direction", { mode: ui.direction.value });
});
ui.colorScheme.addEventListener("change", () => {
  call("set_color_scheme", { scheme: ui.colorScheme.value });
});
ui.fontSize.addEventListener("change", () => {
  call("set_font_size", { size: ui.fontSize.value });
});
ui.model.addEventListener("change", () => {
  call("set_model", { model: ui.model.value });
});
ui.beam.addEventListener("change", () => {
  call("set_beam_size", { beamSize: Number(ui.beam.value) });
});
ui.refreshModels.addEventListener("click", () => {
  ui.refreshModels.disabled = true;
  call("refresh_models");
});
ui.cancelFetch.addEventListener("click", () => {
  call("cancel_fetch");
});
ui.refreshCheckpoints.addEventListener("click", () => {
  call("refresh_checkpoints");
});
ui.removeAllCheckpoints.addEventListener("click", () => {
  call("remove_all_checkpoints");
});
ui.resetHotkeys.addEventListener("click", () => {
  call("reset_hotkeys");
});
ui.checkUpdate.addEventListener("click", () => {
  call("check_update");
});
ui.applyUpdate.addEventListener("click", () => {
  call("apply_update");
});

// キー入力待ちの間は、ページのほかの操作より先にキーを受け取る
window.addEventListener(
  "keydown",
  (event) => {
    if (!event.isComposing && capturing !== null) {
      captureKey(event, capturing);
    }
  },
  { capture: true },
);
