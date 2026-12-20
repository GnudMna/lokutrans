// 履歴の画面の描画と操作
//
// 行をクリックすると入力欄と結果へ戻し (バックエンドがテキストの画面へ切り替える)、削除ボタンでその行を消す
// 戻す・消すには一覧での位置と記録の時刻を添え、操作のあいだに一覧が変わっていればバックエンドが断る
// 検索は届いた一覧を画面で絞るだけで、位置は絞る前のものを送る
// 状態は翻訳やモデル取得の進捗でも届くため、内容が同じ行は作り直さない (選択とフォーカスを保つ)

import { call, element, iconButton, setText, syncChildren, textElement } from "./bridge.ts";
import type { HistoryRowView, HistoryView } from "./state.ts";

// ======================================================================
// 要素
// ======================================================================

const ui = {
  count: element<HTMLSpanElement>("history-count"),
  filter: element<HTMLInputElement>("history-filter"),
  clear: element<HTMLButtonElement>("history-clear"),
  hint: element<HTMLParagraphElement>("history-hint"),
  banner: element<HTMLParagraphElement>("history-banner"),
  message: element<HTMLParagraphElement>("history-message"),
  list: element<HTMLUListElement>("history-list"),
  empty: element<HTMLDivElement>("history-empty"),
  emptyLabel: element<HTMLParagraphElement>("history-empty-label"),
};

// ======================================================================
// 描画
// ======================================================================

/** 直前に描いた状態 */
let current: HistoryView | null = null;

/** 1 行を作る。位置と経過時間は `applyRowState` が反映する */
function row(entry: HistoryRowView): HTMLLIElement {
  const item = document.createElement("li");
  item.className = "history-item";

  const body = document.createElement("button");
  body.type = "button";
  body.className = "history-body";
  body.title = "クリックで入力欄と結果へ戻します";
  const head = document.createElement("span");
  head.className = "history-head";
  head.append(textElement("span", "tag", entry.direction), textElement("span", "caption-text history-age", ""));
  body.append(
    head,
    textElement("span", "history-input", entry.input),
    textElement("span", "history-output", entry.output),
  );
  const position = () => Number(item.dataset["index"]);
  body.addEventListener("click", () => {
    call("restore_history", { index: position(), key: entry.key });
  });

  const actions = document.createElement("span");
  actions.className = "item-actions";
  const restore = iconButton("", "入力欄と結果へ戻す");
  restore.addEventListener("click", () => {
    call("restore_history", { index: position(), key: entry.key });
  });
  const remove = iconButton("", "この履歴を消す");
  remove.addEventListener("click", () => {
    call("remove_history", { index: position(), key: entry.key });
  });
  actions.append(restore, remove);

  item.append(body, actions);
  return item;
}

/** 行を作り直さずに、位置と経過時間を反映する */
function applyRowState(item: Element | undefined, entry: HistoryRowView, index: number) {
  item?.setAttribute("data-index", String(index));
  const age = item?.querySelector<HTMLElement>(".history-age");
  if (age) {
    setText(age, entry.age);
  }
}

/** 検索語を含む行だけを、絞る前の位置と一緒に並べる */
function filtered(state: HistoryView) {
  const query = ui.filter.value.trim().toLocaleLowerCase();
  return state.entries.flatMap((entry, index) => {
    const text = `${entry.input}\n${entry.output}`.toLocaleLowerCase();
    return query === "" || text.includes(query) ? [{ entry, index }] : [];
  });
}

/** 履歴の画面を描く */
export function renderHistory(state: HistoryView) {
  setText(ui.count, state.countLabel);
  ui.clear.disabled = state.entries.length === 0;
  ui.filter.disabled = state.entries.length === 0;
  setText(ui.hint, state.hint);

  ui.banner.hidden = state.blocked === null;
  setText(ui.banner, state.blocked ?? "");
  ui.message.hidden = state.message === null;
  setText(ui.message, state.message ?? "");

  const rows = filtered(state);
  syncChildren(
    ui.list,
    rows,
    ({ entry }) => JSON.stringify([entry.key, entry.direction, entry.input, entry.output]),
    ({ entry }) => [row(entry)],
  );
  rows.forEach(({ entry, index }, position) => {
    applyRowState(ui.list.children[position], entry, index);
  });
  ui.empty.hidden = rows.length !== 0;
  setText(ui.emptyLabel, state.entries.length === 0 ? state.emptyLabel : "一致する履歴はありません");

  current = state;
}

// ======================================================================
// 操作
// ======================================================================

ui.clear.addEventListener("click", () => {
  call("clear_history");
});
ui.filter.addEventListener("input", () => {
  if (current) {
    renderHistory(current);
  }
});
