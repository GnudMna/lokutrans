// ファイル翻訳の画面の描画と操作
//
// ファイルの選択はダイアログとドロップで行い、どちらもバックエンドが受ける (WebView2 はドロップしたファイルのパスをページへ渡さない)
// 押せるかどうかと押せない理由は、届いた状態をそのまま使う
// 状態は進捗のたびに届くため、内容が同じ要素と文言は作り直さない (選択とフォーカスを保つ)

import { call, element, fillOptions, glyph, iconButton, infoBar, textElement } from "./bridge.ts";
import {
  canCancel,
  canTranslate,
  outputDirTone,
  pickMoreLabel,
  popoverPosition,
  resultKind,
  resumeNoteText,
} from "./file-logic.ts";
import type { FileView, OptionView, PathView } from "./state.ts";

// ======================================================================
// 要素
// ======================================================================

const ui = {
  dropZone: element<HTMLElement>("drop-zone"),
  dropEmpty: element<HTMLDivElement>("drop-empty"),
  pickEmpty: element<HTMLButtonElement>("pick-empty"),
  listBlock: element<HTMLDivElement>("file-list-block"),
  list: element<HTMLUListElement>("file-list"),
  commonDir: element<HTMLParagraphElement>("common-dir"),
  listActions: element<HTMLDivElement>("file-list-actions"),
  pickMore: element<HTMLButtonElement>("pick-more"),
  formatDetails: element<HTMLDivElement>("format-details"),
  options: element<HTMLDivElement>("file-options"),
  direction: element<HTMLSelectElement>("file-direction"),
  layout: element<HTMLSelectElement>("file-layout"),
  output: element<HTMLSelectElement>("file-output"),
  outputDirRow: element<HTMLDivElement>("output-dir-row"),
  pickOutputDir: element<HTMLButtonElement>("pick-output-dir"),
  outputDir: element<HTMLSpanElement>("output-dir"),
  plan: element<HTMLElement>("plan"),
  planCaption: element<HTMLHeadingElement>("plan-caption"),
  planBlocked: element<HTMLParagraphElement>("plan-blocked"),
  planTable: element<HTMLDivElement>("plan-table"),
  planRows: element<HTMLDivElement>("plan-rows"),
  planNote: element<HTMLParagraphElement>("plan-note"),
  progress: element<HTMLElement>("file-progress"),
  progressLabel: element<HTMLSpanElement>("file-progress-label"),
  progressPercent: element<HTMLSpanElement>("file-progress-percent"),
  progressBar: element<HTMLDivElement>("file-progress-bar"),
  results: element<HTMLElement>("file-results"),
  cancel: element<HTMLButtonElement>("cancel-files"),
  spinner: element<HTMLSpanElement>("file-spinner"),
  clear: element<HTMLButtonElement>("clear-files"),
  pick: element<HTMLButtonElement>("pick-files"),
  fresh: element<HTMLButtonElement>("translate-fresh"),
  translate: element<HTMLButtonElement>("translate-files"),
};

// ======================================================================
// 描画
// ======================================================================

/** 直前に描いた状態 */
let current: FileView | null = null;

/** 一覧の子を作ったときの内容 */
const renderKeys = new WeakMap<Element, string>();

/** 文言が変わるときだけ書き換える (同じ文言でも代入すると選択が外れる) */
function setText(node: HTMLElement, text: string) {
  if (node.textContent !== text) {
    node.textContent = text;
  }
}

/**
 * 一覧の子を項目に合わせる。内容が同じ項目の要素は、作り直さず動かさない
 *
 * @param keyOf - 項目の内容を表す文字列。一覧の中で重ならないこと
 */
function syncChildren<T>(
  parent: HTMLElement,
  items: T[],
  keyOf: (item: T, index: number) => string,
  create: (item: T, index: number) => HTMLElement[],
) {
  const previous = new Map<string, Element[]>();
  for (const child of Array.from(parent.children)) {
    const key = renderKeys.get(child) ?? "";
    previous.set(key, [...(previous.get(key) ?? []), child]);
  }
  const next = items.flatMap((item, index) => {
    const key = keyOf(item, index);
    const kept = previous.get(key);
    if (kept !== undefined) {
      return kept;
    }
    const created = create(item, index);
    for (const node of created) {
      renderKeys.set(node, key);
    }
    return created;
  });
  // 先に要らない要素を外し、残す要素を動かさずに済ませる (DOM 上で動かすとフォーカスが外れる)
  const keep = new Set(next);
  for (const child of Array.from(parent.children)) {
    if (!keep.has(child)) {
      child.remove();
    }
  }
  next.forEach((node, index) => {
    if (parent.children[index] !== node) {
      parent.insertBefore(node, parent.children[index] ?? null);
    }
  });
}

/** 名前を出し、ツールチップにパスの全体を出す要素を作る */
function pathElement(path: PathView, className: string) {
  const node = textElement("span", className, path.name);
  node.title = path.path;
  return node;
}

/** 選んだファイルの 1 行を作る */
function fileRow(row: FileView["rows"][number], index: number) {
  const item = document.createElement("li");
  item.className = "file-row";
  item.append(glyph(""), pathElement(row, "file-name"));
  if (row.sizeWarning !== null) {
    const large = textElement("span", "tag warn", "サイズ大");
    large.title = row.sizeWarning;
    item.append(large);
  }
  if (row.removable) {
    const remove = iconButton("", "一覧から外す");
    remove.setAttribute("aria-label", `${row.name} を一覧から外す`);
    remove.addEventListener("click", () => {
      call("remove_file", { index, path: row.path });
    });
    item.append(remove);
  } else {
    item.append(textElement("span", "tag file-state", ""));
  }
  return item;
}

/** 翻訳の進み具合で変わる部分を、行を作り直さずに反映する */
function applyRowState(item: Element | undefined, row: FileView["rows"][number]) {
  const state = item?.querySelector<HTMLElement>(".file-state");
  if (state) {
    setText(state, row.stateLabel);
    state.dataset["state"] = row.state;
  }
}

/** 保存先の表の 1 行を作る */
function planRow(row: NonNullable<FileView["plan"]>["rows"][number]) {
  const node = document.createElement("div");
  node.className = "plan-row";
  node.setAttribute("role", "row");
  const input = document.createElement("span");
  input.setAttribute("role", "cell");
  input.append(pathElement(row.input, "plan-path"));
  const outputs = document.createElement("span");
  outputs.setAttribute("role", "cell");
  outputs.className = "plan-outputs";
  outputs.append(...row.outputs.map((output) => pathElement(output, "plan-path")));
  const folder = textElement("span", "plan-path muted", row.folder ?? "");
  folder.setAttribute("role", "cell");
  folder.title = row.folder ?? "";
  node.append(input, outputs, folder);
  return node;
}

/** 保存したファイル 1 つの行 (名前 / 開く / フォルダを表示) を作る */
function outputRow(output: PathView) {
  const node = document.createElement("div");
  node.className = "output-row";
  const open = iconButton("", "関連付けられたアプリで開く");
  open.addEventListener("click", () => {
    call("open_output", { path: output.path });
  });
  const reveal = iconButton("", "エクスプローラーで表示する");
  reveal.addEventListener("click", () => {
    call("reveal_output", { path: output.path });
  });
  node.append(glyph(""), pathElement(output, "output-name"), open, reveal);
  return node;
}

/** 1 つのファイルの結果を作る */
function resultBlock(result: FileView["results"][number]) {
  const nodes: HTMLElement[] = [];
  const kind = resultKind(result);
  if (kind === "done") {
    const block = document.createElement("div");
    block.className = "result-card";
    const head = document.createElement("p");
    head.className = "result-head";
    const done = glyph("");
    done.classList.add("result-glyph");
    head.append(done, textElement("span", "result-text", result.text ?? ""));
    if (result.name !== null) {
      block.append(textElement("p", "result-name", result.name));
    }
    block.append(head);
    block.append(...result.outputs.map(outputRow));
    block.append(...result.warnings.map((warning) => infoBar("warn", warning)));
    nodes.push(block);
  } else if (kind === "failed") {
    const text = document.createElement("span");
    if (result.name !== null) {
      text.append(textElement("strong", "", result.name), document.createElement("br"));
    }
    text.append(result.text ?? "");
    nodes.push(infoBar("error", text));
  } else if (kind === "caption") {
    nodes.push(textElement("p", "caption-text", result.text ?? ""));
  }
  if (result.resumeNote !== null) {
    nodes.push(textElement("p", "caption-text", resumeNoteText(result.name, result.resumeNote)));
  }
  return nodes;
}

/** 操作ボタンへ表示名・説明・押せるかを反映する */
function applyAction(button: HTMLButtonElement, action: FileView["mainAction"]) {
  setText(button, action.label);
  button.disabled = !action.enabled;
  button.title = action.disabledReason ?? action.hint;
}

/** 選んでいる値の説明をツールチップへ出す */
function describeSelection<T>(select: HTMLSelectElement, options: OptionView<T>[]) {
  const selected = options.find((option) => String(option.value) === select.value);
  select.title = selected?.description ?? "";
}

/** ファイル翻訳の作業領域を描く */
export function renderFile(view: FileView) {
  const running = view.phase !== "idle";
  const empty = view.rows.length === 0;
  const hasResults = view.results.length > 0;

  ui.dropZone.classList.toggle("empty", empty);
  ui.dropZone.classList.toggle("hover", view.dropHover);
  ui.dropEmpty.hidden = !empty;
  ui.pickEmpty.disabled = running;
  ui.listBlock.hidden = empty;
  syncChildren(
    ui.list,
    view.rows,
    // 外すボタンは位置を送るため、位置が変わった行は作り直す
    (row, index) => JSON.stringify([index, row.path, row.name, row.sizeWarning, row.removable]),
    (row, index) => [fileRow(row, index)],
  );
  view.rows.forEach((row, index) => {
    applyRowState(ui.list.children[index], row);
  });
  setText(ui.commonDir, view.commonDir ?? "");
  ui.commonDir.title = view.commonDir ?? "";
  ui.commonDir.hidden = view.commonDir === null;
  ui.listActions.hidden = running;
  const pickMore = pickMoreLabel(hasResults);
  setText(ui.pickMore, pickMore.text);
  ui.pickMore.title = pickMore.title;
  setText(ui.formatDetails, view.formatDetails);

  fillOptions(ui.direction, view.directionOptions, view.direction);
  describeSelection(ui.direction, view.directionOptions);
  fillOptions(ui.layout, view.layoutOptions, view.layout);
  describeSelection(ui.layout, view.layoutOptions);
  fillOptions(ui.output, view.outputOptions, view.output);
  describeSelection(ui.output, view.outputOptions);
  ui.options.classList.toggle("disabled", running);
  for (const control of [ui.direction, ui.layout, ui.output, ui.pickOutputDir]) {
    control.disabled = running;
  }
  ui.outputDirRow.hidden = view.outputDir === null;
  if (view.outputDir !== null) {
    const dir = view.outputDir;
    setText(ui.outputDir, dir.path ?? "未選択");
    ui.outputDir.title = dir.path ?? "";
    ui.outputDir.dataset["tone"] = outputDirTone(dir);
  }

  ui.plan.hidden = view.plan === null;
  if (view.plan !== null) {
    setText(ui.planCaption, view.plan.caption);
    ui.planBlocked.hidden = view.plan.blocked === null;
    setText(ui.planBlocked, view.plan.blocked ?? "");
    ui.planTable.hidden = view.plan.blocked !== null;
    syncChildren(
      ui.planRows,
      view.plan.rows,
      (row) => JSON.stringify(row),
      (row) => [planRow(row)],
    );
    ui.planNote.hidden = view.plan.note === null;
    setText(ui.planNote, view.plan.note ?? "");
  }

  ui.progress.hidden = view.progress === null;
  if (view.progress !== null) {
    setText(ui.progressLabel, view.progress.label);
    setText(ui.progressPercent, `${view.progress.percent}%`);
    ui.progressBar.style.width = `${view.progress.percent}%`;
  }

  ui.results.hidden = !hasResults;
  syncChildren(ui.results, view.results, (result, index) => JSON.stringify([index, result]), resultBlock);

  ui.cancel.hidden = !running;
  ui.cancel.disabled = view.phase === "cancelling";
  ui.spinner.hidden = !running;
  ui.clear.disabled = !view.canClear;
  ui.pick.disabled = running;
  // 空のときはドロップ領域の中に同じボタンがある
  ui.pick.hidden = empty;
  applyAction(ui.translate, view.mainAction);
  ui.fresh.hidden = view.freshAction === null;
  if (view.freshAction !== null) {
    applyAction(ui.fresh, view.freshAction);
  }

  current = view;
}

/** Ctrl+Enter と同じく、主ボタンを押したときの操作を行う */
export function translateFiles() {
  if (canTranslate(current)) {
    call("translate_files", { fresh: false });
  }
}

/** 訳している途中なら取り消す */
export function cancelFiles(): boolean {
  if (!canCancel(current)) {
    return false;
  }
  call("cancel_file_translate");
  return true;
}

// ======================================================================
// 対応形式と注意点
// ======================================================================

/** クリックで開いたままにしているか */
let detailsPinned = false;

/** 案内の下へ説明を出す */
function showDetails(anchor: HTMLElement) {
  const rect = anchor.getBoundingClientRect();
  const pop = ui.formatDetails;
  pop.hidden = false;
  const { left, top } = popoverPosition(
    rect,
    { width: pop.offsetWidth, height: pop.offsetHeight },
    { width: window.innerWidth, height: window.innerHeight },
  );
  pop.style.left = `${left}px`;
  pop.style.top = `${top}px`;
}

function hideDetails() {
  detailsPinned = false;
  ui.formatDetails.hidden = true;
}

for (const anchor of document.querySelectorAll<HTMLButtonElement>(".format-details")) {
  // ポインタを合わせると待たずに出し、クリックするともう一度押すか外側を押すまで残す
  anchor.addEventListener("mouseenter", () => {
    showDetails(anchor);
  });
  anchor.addEventListener("mouseleave", () => {
    if (!detailsPinned) {
      ui.formatDetails.hidden = true;
    }
  });
  anchor.addEventListener("click", (event) => {
    event.stopPropagation();
    if (detailsPinned) {
      hideDetails();
    } else {
      detailsPinned = true;
      showDetails(anchor);
    }
  });
}
document.addEventListener("click", (event) => {
  if (detailsPinned && !ui.formatDetails.contains(event.target as Node)) {
    hideDetails();
  }
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !ui.formatDetails.hidden) {
    hideDetails();
  }
});

// ======================================================================
// 操作
// ======================================================================

ui.pickEmpty.addEventListener("click", () => {
  call("pick_files");
});
ui.pickMore.addEventListener("click", () => {
  call("pick_files");
});
ui.pick.addEventListener("click", () => {
  call("pick_files");
});
ui.clear.addEventListener("click", () => {
  call("clear_files");
});
ui.cancel.addEventListener("click", () => {
  call("cancel_file_translate");
});
ui.translate.addEventListener("click", () => {
  call("translate_files", { fresh: false });
});
ui.fresh.addEventListener("click", () => {
  call("translate_files", { fresh: true });
});
ui.pickOutputDir.addEventListener("click", () => {
  call("pick_output_dir");
});
ui.direction.addEventListener("change", () => {
  call("set_direction", { mode: ui.direction.value });
});
ui.layout.addEventListener("change", () => {
  call("set_file_layout", { layout: ui.layout.value });
});
ui.output.addEventListener("change", () => {
  call("set_file_output", { output: ui.output.value });
});
