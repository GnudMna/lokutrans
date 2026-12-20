// 用語集の画面の描画と操作
//
// 追加は入力欄の語句をそのまま送り、検証と上書きの判断はバックエンドに任せる
// 足せたときだけ (`addedCount` が増えたら) 入力欄を空にする
// 消すには語句と方向を添え、操作のあいだに一覧が変わっていればバックエンドが断る
// 検索は届いた一覧を画面で絞るだけで、位置は絞る前のものを送る
// 状態は翻訳やモデル取得の進捗でも届くため、内容が同じ行は作り直さない (選択とフォーカスを保つ)

import { call, element, iconButton, setText, syncChildren, textElement } from "./bridge.ts";
import type { GlossaryRowView, GlossaryView } from "./state.ts";

// ======================================================================
// 要素
// ======================================================================

const ui = {
  count: element<HTMLSpanElement>("glossary-count"),
  filter: element<HTMLInputElement>("glossary-filter"),
  banner: element<HTMLParagraphElement>("glossary-banner"),
  editor: element<HTMLFormElement>("glossary-editor"),
  source: element<HTMLInputElement>("glossary-source"),
  target: element<HTMLInputElement>("glossary-target"),
  sourceLanguage: element<HTMLSelectElement>("glossary-source-language"),
  targetLanguage: element<HTMLSelectElement>("glossary-target-language"),
  way: element<HTMLSelectElement>("glossary-way"),
  add: element<HTMLButtonElement>("glossary-add"),
  message: element<HTMLParagraphElement>("glossary-message"),
  list: element<HTMLUListElement>("glossary-list"),
  empty: element<HTMLDivElement>("glossary-empty"),
  emptyLabel: element<HTMLParagraphElement>("glossary-empty-label"),
};

// ======================================================================
// 描画
// ======================================================================

/** 直前に描いた状態 */
let current: GlossaryView | null = null;
/** 入力欄へ最後に反映した、用語を足せた回数 */
let appliedAddedCount: number | null = null;

/** 1 行を作る。位置は描くたびに `data-index` へ入れる */
function row(entry: GlossaryRowView): HTMLLIElement {
  const item = document.createElement("li");
  item.className = "glossary-item";
  item.title = `${entry.source} → ${entry.target}`;
  const remove = iconButton("", "この用語を消す");
  remove.addEventListener("click", () => {
    call("remove_glossary", { index: Number(item.dataset["index"]), source: entry.source, key: entry.key });
  });
  item.append(
    textElement("span", "glossary-source", entry.source),
    textElement("span", "glossary-target", entry.target),
    textElement("span", "tag", entry.scopeLabel),
    remove,
  );
  return item;
}

/** 選択肢を初回だけ作る。選んでいる値は利用者のものを残す */
function fillOnce(select: HTMLSelectElement, options: GlossaryView["wayOptions"], initial: string) {
  if (select.options.length !== 0) {
    return;
  }
  select.replaceChildren(
    ...options.map((option) => {
      const node = document.createElement("option");
      node.value = option.value;
      node.textContent = option.label;
      if (option.description) {
        node.title = option.description;
      }
      return node;
    }),
  );
  select.value = initial;
}

/** 言語と向きの選択肢を用意する */
function fillChoices(state: GlossaryView) {
  fillOnce(ui.sourceLanguage, state.languageOptions, state.defaultSourceLanguage);
  fillOnce(ui.targetLanguage, state.languageOptions, state.defaultTargetLanguage);
  fillOnce(ui.way, state.wayOptions, state.wayOptions[0]?.value ?? "");
}

/** 検索語を含む行だけを、絞る前の位置と一緒に並べる */
function filtered(state: GlossaryView) {
  const query = ui.filter.value.trim().toLocaleLowerCase();
  return state.entries.flatMap((entry, index) => {
    const text = `${entry.source}\n${entry.target}`.toLocaleLowerCase();
    return query === "" || text.includes(query) ? [{ entry, index }] : [];
  });
}

/** 用語集の画面を描く */
export function renderGlossary(state: GlossaryView) {
  setText(ui.count, state.countLabel);
  fillChoices(state);
  ui.add.disabled = state.full;
  ui.add.title = state.full ? "用語集が上限に達しています" : "用語集へ追加します。同じ語句なら訳を上書きします";
  ui.filter.disabled = state.entries.length === 0;

  ui.banner.hidden = state.blocked === null;
  setText(ui.banner, state.blocked ?? "");
  ui.message.hidden = state.message === null;
  setText(ui.message, state.message ?? "");

  // 開き直した直後の回数は基準にするだけで、入力欄は消さない
  if (appliedAddedCount !== null && state.addedCount !== appliedAddedCount) {
    ui.source.value = "";
    ui.target.value = "";
    ui.source.focus();
  }
  appliedAddedCount = state.addedCount;

  const rows = filtered(state);
  syncChildren(
    ui.list,
    rows,
    ({ entry }) => JSON.stringify(entry),
    ({ entry }) => [row(entry)],
  );
  rows.forEach(({ index }, position) => {
    ui.list.children[position]?.setAttribute("data-index", String(index));
  });
  ui.list.hidden = rows.length === 0;
  ui.empty.hidden = rows.length !== 0;
  setText(ui.emptyLabel, state.entries.length === 0 ? "まだ用語はありません" : "一致する用語はありません");

  current = state;
}

// ======================================================================
// 操作
// ======================================================================

ui.editor.addEventListener("submit", (event) => {
  event.preventDefault();
  if (ui.add.disabled) {
    return;
  }
  call("add_glossary", {
    source: ui.source.value,
    target: ui.target.value,
    sourceLanguage: ui.sourceLanguage.value,
    targetLanguage: ui.targetLanguage.value,
    way: ui.way.value,
  });
});
ui.filter.addEventListener("input", () => {
  if (current) {
    renderGlossary(current);
  }
});
