// 履歴の画面の描画と操作
//
// 行をクリックすると入力欄と結果へ戻し (バックエンドがテキストの画面へ切り替える)、削除ボタンでその行を消す
// 戻す・消すには一覧での位置と記録の時刻を添え、操作のあいだに一覧が変わっていればバックエンドが断る
// 検索は届いた一覧を画面で絞るだけで、位置は絞る前のものを送る

import { call, element, iconButton, textElement } from "./bridge.ts";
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

/** 1 行を作る */
function row(entry: HistoryRowView, index: number): HTMLLIElement {
  const item = document.createElement("li");
  item.className = "history-item";

  const body = document.createElement("button");
  body.type = "button";
  body.className = "history-body";
  body.title = "クリックで入力欄と結果へ戻します";
  const head = document.createElement("span");
  head.className = "history-head";
  head.append(textElement("span", "tag", entry.direction), textElement("span", "caption-text", entry.age));
  body.append(
    head,
    textElement("span", "history-input", entry.input),
    textElement("span", "history-output", entry.output),
  );
  body.addEventListener("click", () => {
    call("restore_history", { index, key: entry.key });
  });

  const actions = document.createElement("span");
  actions.className = "item-actions";
  const restore = iconButton("", "入力欄と結果へ戻す");
  restore.addEventListener("click", () => {
    call("restore_history", { index, key: entry.key });
  });
  const remove = iconButton("", "この履歴を消す");
  remove.addEventListener("click", () => {
    call("remove_history", { index, key: entry.key });
  });
  actions.append(restore, remove);

  item.append(body, actions);
  return item;
}

/** 検索語を含む行だけを、絞る前の位置と一緒に並べる */
function filtered(state: HistoryView): HTMLLIElement[] {
  const query = ui.filter.value.trim().toLocaleLowerCase();
  return state.entries.flatMap((entry, index) => {
    const text = `${entry.input}\n${entry.output}`.toLocaleLowerCase();
    return query === "" || text.includes(query) ? [row(entry, index)] : [];
  });
}

/** 履歴の画面を描く */
export function renderHistory(state: HistoryView) {
  ui.count.textContent = state.countLabel;
  ui.clear.disabled = state.entries.length === 0;
  ui.filter.disabled = state.entries.length === 0;
  ui.hint.textContent = state.hint;

  ui.banner.hidden = state.blocked === null;
  ui.banner.textContent = state.blocked ?? "";
  ui.message.hidden = state.message === null;
  ui.message.textContent = state.message ?? "";

  const rows = filtered(state);
  ui.list.replaceChildren(...rows);
  ui.empty.hidden = rows.length !== 0;
  ui.emptyLabel.textContent = state.entries.length === 0 ? state.emptyLabel : "一致する履歴はありません";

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
