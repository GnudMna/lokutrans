// 翻訳ウィンドウの描画と操作
//
// 状態はバックエンドが持ち、届いたものをそのまま描く
// 操作は送るだけで、結果は次に届く状態で反映する
// 左端のナビゲーションで開く画面 (テキスト・ファイル・履歴・用語集・設定) もバックエンドが持ち、
// 開いている画面の状態だけが届く。各画面の描画は画面ごとのファイルに分ける

import { applyAppearance, call, connect, element, fillOptions, infoBar } from "./bridge.ts";
import { installContextMenu } from "./context-menu.ts";
import { cancelFiles, renderFile, translateFiles } from "./file.ts";
import { renderGlossary } from "./glossary.ts";
import { renderHistory } from "./history.ts";
import { keyAction, pendingInput, pendingOutput } from "./main-logic.ts";
import { renderSettings } from "./settings.ts";
import type { ViewState, WorkspaceMode } from "./state.ts";

// ======================================================================
// 定数と要素
// ======================================================================

/** 「コピー済み」を出しておく時間 */
const COPIED_MS = 2000;

const ui = {
  railItems: [...document.querySelectorAll<HTMLButtonElement>(".rail-item")],
  pages: {
    text: element<HTMLElement>("page-text"),
    file: element<HTMLElement>("page-file"),
    history: element<HTMLElement>("page-history"),
    glossary: element<HTMLElement>("page-glossary"),
    settings: element<HTMLElement>("page-settings"),
  } satisfies Record<WorkspaceMode, HTMLElement>,
  model: element<HTMLSelectElement>("model"),
  banners: element<HTMLDivElement>("banners"),
  fetch: element<HTMLDivElement>("fetch"),
  source: element<HTMLSelectElement>("source"),
  target: element<HTMLSelectElement>("target"),
  input: element<HTMLTextAreaElement>("input"),
  output: element<HTMLTextAreaElement>("output"),
  detection: element<HTMLSpanElement>("detection"),
  length: element<HTMLSpanElement>("length"),
  truncated: element<HTMLSpanElement>("truncated"),
  glossaryMissed: element<HTMLSpanElement>("glossary-missed"),
  changedLiterals: element<HTMLSpanElement>("changed-literals"),
  inputCount: element<HTMLSpanElement>("input-count"),
  outputCount: element<HTMLSpanElement>("output-count"),
  clear: element<HTMLButtonElement>("clear"),
  paste: element<HTMLButtonElement>("paste"),
  cancel: element<HTMLButtonElement>("cancel"),
  translate: element<HTMLButtonElement>("translate"),
  swap: element<HTMLButtonElement>("swap"),
  copy: element<HTMLButtonElement>("copy"),
  copyLabel: element<HTMLSpanElement>("copy-label"),
  hint: element<HTMLSpanElement>("hint"),
  status: element<HTMLSpanElement>("status"),
  statusText: element<HTMLSpanElement>("status-text"),
};

// ======================================================================
// 描画
// ======================================================================

/** 直前に描いた状態 */
let current: ViewState | null = null;
/** 入力欄へ最後に反映したバックエンドの書き換え回数 */
let appliedInputRev = -1;
/** 出力欄へ最後に反映したバックエンドの書き換え回数 */
let appliedOutputRev = -1;
/** 出力欄の内容。`output` は書き換わったときしか届かないので、ここへ持つ */
let outputText = "";
/** 「コピー済み」を消すタイマー */
let copiedTimer: number | undefined;

/** 文字数を表示する。空なら出さない */
function charCount(text: string): string {
  const count = Array.from(text).length;
  return count === 0 ? "" : `${count.toLocaleString("ja-JP")} 文字`;
}

/** 消去ボタンの有効・無効を、欄の内容と翻訳中かどうかに合わせる */
function renderClear(translating: boolean) {
  ui.clear.disabled = translating || (ui.input.value === "" && outputText === "");
}

/** ナビゲーションと画面の表示を切り替え、処理中の画面に印を付ける */
function renderShell(state: ViewState) {
  const busy: Partial<Record<WorkspaceMode, boolean>> = {
    text: state.translating,
    file: state.fileRunning,
  };
  for (const item of ui.railItems) {
    const page = item.dataset["page"] as WorkspaceMode;
    const active = page === state.workspace;
    item.classList.toggle("active", active);
    item.setAttribute("aria-current", active ? "page" : "false");
    item.classList.toggle("busy", busy[page] === true);
  }
  for (const [page, node] of Object.entries(ui.pages)) {
    node.hidden = page !== state.workspace;
  }
}

/** 上端の注意書きとモデル取得の進み具合を描く */
function renderBanners(state: ViewState) {
  ui.banners.replaceChildren(...state.banners.map((banner) => infoBar(banner.tone, banner.text)));
  ui.fetch.hidden = state.fetchPercent === null;
  const bar = ui.fetch.firstElementChild as HTMLElement | null;
  if (bar) {
    bar.style.width = `${state.fetchPercent ?? 0}%`;
  }
}

/** テキストの画面を描く */
function renderText(state: ViewState) {
  fillOptions(ui.model, state.modelOptions, state.model);
  ui.model.disabled = state.modelBlocker !== null;
  ui.model.title = state.modelBlocker ?? "";

  fillOptions(ui.source, state.languages.sourceOptions, state.languages.source);
  fillOptions(ui.target, state.languages.targetOptions, state.languages.target);

  const input = pendingInput(state, appliedInputRev);
  if (input) {
    ui.input.value = input.text;
    appliedInputRev = input.rev;
  }
  const output = pendingOutput(state, appliedOutputRev);
  if (output) {
    outputText = output.text;
    appliedOutputRev = output.rev;
    ui.output.value = outputText;
  }
  ui.output.classList.toggle("pending", state.translating);
  ui.detection.textContent = state.detectionHint ?? "";
  ui.length.textContent = state.lengthHint ?? "";
  ui.truncated.textContent =
    state.truncated === 0
      ? ""
      : state.truncated === 1
        ? "長い文や段落の後半が切れている可能性があります"
        : `長い文や段落 ${state.truncated} 件の後半が切れている可能性があります`;
  ui.glossaryMissed.textContent =
    state.glossaryMissed === 0 ? "" : `${state.glossaryMissed} 文は用語集の指定訳を適用できていません`;
  ui.changedLiterals.textContent =
    state.changedLiterals === 0 ? "" : `${state.changedLiterals} 文は URL やメールアドレスが変わった可能性があります`;
  ui.inputCount.textContent = charCount(ui.input.value);
  ui.outputCount.textContent = charCount(outputText);

  ui.translate.disabled = !state.engineAvailable || state.textBlocker !== null;
  ui.translate.title =
    state.textBlocker ??
    (state.translating
      ? "実行中の翻訳を止めて、入力欄を翻訳します (Ctrl+Enter)"
      : "入力欄の文章を翻訳します (Ctrl+Enter)");
  ui.cancel.hidden = !state.translating;
  renderClear(state.translating);
  ui.swap.disabled = state.translating;
  ui.copy.disabled = outputText === "";

  if (current && state.copyCount > current.copyCount) {
    ui.copyLabel.textContent = "コピー済み";
    ui.copy.classList.add("done");
    window.clearTimeout(copiedTimer);
    copiedTimer = window.setTimeout(() => {
      ui.copyLabel.textContent = "コピー";
      ui.copy.classList.remove("done");
    }, COPIED_MS);
  }
}

/** 状態を描く */
function render(state: ViewState) {
  applyAppearance(state.theme, state.fontScale);
  renderShell(state);
  renderBanners(state);
  renderText(state);
  if (state.file !== null) {
    renderFile(state.file);
  }
  if (state.history !== null) {
    renderHistory(state.history);
  }
  if (state.glossary !== null) {
    renderGlossary(state.glossary);
  }
  renderSettings(state);

  ui.hint.textContent = state.footerHint;
  ui.status.dataset["tone"] = state.status.tone;
  ui.statusText.textContent = state.status.text;
  ui.status.title = state.status.text;

  current = state;
}

// ======================================================================
// 操作
// ======================================================================

/** 打鍵が止まってから入力欄をバックエンドへ送るまでの待ち */
const INPUT_SEND_MS = 150;
/** 入力欄の送信待ちタイマー。待っていなければ `undefined` */
let inputTimer: number | undefined;

/** 待っている入力欄の送信を今すぐ行う */
function flushInput() {
  if (inputTimer === undefined) {
    return;
  }
  window.clearTimeout(inputTimer);
  inputTimer = undefined;
  // 未反映の -1 は `u64` に入らないので 0 へ丸める
  const inputRev = Math.max(appliedInputRev, 0);
  call("set_input", { text: ui.input.value, inputRev });
}

/**
 * 入力欄の内容をバックエンドへ揃えてから操作を送る
 *
 * @remarks
 * 入力欄は打鍵ごとには送らない。入力欄を読む操作 (入れ替え・消去など) の前に送り切る
 *
 * @param command - 操作の名前
 * @param args - 操作の引数
 */
function act(command: string, args?: Record<string, unknown>) {
  flushInput();
  call(command, args);
}

function requestTranslate() {
  if (current && (!current.engineAvailable || current.textBlocker !== null)) {
    return;
  }
  // 翻訳は本文を直接送るので、待っている入力欄の送信は要らない
  window.clearTimeout(inputTimer);
  inputTimer = undefined;
  call("translate", { text: ui.input.value });
}

for (const item of ui.railItems) {
  item.addEventListener("click", () => {
    act("set_workspace", { mode: item.dataset["page"] as WorkspaceMode });
  });
}
ui.input.addEventListener("input", () => {
  ui.inputCount.textContent = charCount(ui.input.value);
  // 方向を固定していると打鍵では状態が届かないので、ここで切り替える
  renderClear(current?.translating === true);
  window.clearTimeout(inputTimer);
  inputTimer = window.setTimeout(flushInput, INPUT_SEND_MS);
});
ui.translate.addEventListener("click", requestTranslate);
ui.cancel.addEventListener("click", () => {
  act("cancel_translate");
});
ui.clear.addEventListener("click", () => {
  act("clear_panes");
});
ui.paste.addEventListener("click", () => {
  act("paste_input");
});
ui.copy.addEventListener("click", () => {
  act("copy_output");
});
ui.swap.addEventListener("click", () => {
  act("swap_sides");
});
// 訳す元と訳し先は組で送り、バックエンドが方向を決める (訳し先の自動も含む)
function sendLanguages() {
  act("set_languages", { source: ui.source.value, target: ui.target.value });
}
ui.source.addEventListener("change", sendLanguages);
ui.target.addEventListener("change", sendLanguages);
ui.model.addEventListener("change", () => {
  act("set_model", { model: ui.model.value });
});

installContextMenu();

document.addEventListener("keydown", (event) => {
  switch (keyAction(current, event)) {
    case "translate":
      event.preventDefault();
      requestTranslate();
      break;
    case "cancelTranslate":
      event.preventDefault();
      call("cancel_translate");
      break;
    case "copyOutput":
      event.preventDefault();
      call("copy_output");
      break;
    case "translateFiles":
      event.preventDefault();
      translateFiles();
      break;
    case "cancelFiles":
      if (cancelFiles()) {
        event.preventDefault();
      }
      break;
    case null:
      break;
  }
});

// ======================================================================
// 起動
// ======================================================================

connect<ViewState>("ready", render);
