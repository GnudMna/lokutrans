// バックエンドとのやり取りと、画面共通の見た目の反映・部品の組み立て
//
// 状態はバックエンドが `window.lokutrans.receive` へ渡す。操作は `window.ipc.postMessage` で送る (src/webui/ipc.rs の `UiMessage`)

import type { OptionView } from "./state.ts";

declare global {
  interface Window {
    /** wry が差し込む、バックエンドへの送り口 */
    ipc: { postMessage(message: string): void };
    /** バックエンドが状態を渡す受け口 */
    lokutrans?: { receive(state: unknown): void };
  }
}

/** バックエンドへ操作を送る */
export function call(command: string, args?: Record<string, unknown>) {
  window.ipc.postMessage(JSON.stringify({ cmd: command, ...args }));
}

/**
 * 状態の受け口を置き、読み込みが終わったことをバックエンドへ伝える
 *
 * @param readyCommand - 読み込み完了を伝える操作名
 * @param render - 届いた状態を描く関数
 */
export function connect<T>(readyCommand: string, render: (state: T) => void) {
  window.lokutrans = {
    receive: (state) => {
      render(state as T);
    },
  };
  call(readyCommand);
}

/** 配色と文字サイズをページへ反映する */
export function applyAppearance(theme: "dark" | "light", fontScale: number) {
  const root = document.documentElement;
  root.dataset["theme"] = theme;
  root.style.setProperty("--font-scale", String(fontScale));
}

/**
 * id から要素を引く
 *
 * @param id - 探す要素の id
 * @returns 見つかった要素。型 `T` は呼び出し側の指定を信じる
 * @throws 要素が無い場合。ページの組み立て誤りなので止める
 */
export function element<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (!found) {
    throw new Error(`#${id} がありません`);
  }
  return found as T;
}

/** 選択肢を作り直し、選んでいる値を合わせる */
export function fillOptions<T extends string | number>(select: HTMLSelectElement, options: OptionView<T>[], value: T) {
  const signature = options.map((option) => `${option.value}:${option.label}`).join("|");
  if (select.dataset["signature"] !== signature) {
    select.replaceChildren(
      ...options.map((option) => {
        const node = document.createElement("option");
        node.value = String(option.value);
        node.textContent = option.label;
        if (option.description) {
          node.title = option.description;
        }
        return node;
      }),
    );
    select.dataset["signature"] = signature;
  }
  select.value = String(value);
}

/** テキストだけの要素を作る */
export function textElement<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text: string) {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = text;
  return node;
}

/**
 * Segoe Fluent Icons のアイコンを作る
 *
 * @param code - アイコンの文字 (`""` など)
 */
export function glyph(code: string): HTMLSpanElement {
  const node = textElement("span", "glyph", code);
  node.setAttribute("aria-hidden", "true");
  return node;
}

/**
 * アイコンだけのボタンを作る
 *
 * @param code - アイコンの文字
 * @param label - 読み上げとツールチップの文言
 */
export function iconButton(code: string, label: string): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "icon-button";
  button.title = label;
  button.setAttribute("aria-label", label);
  button.append(glyph(code));
  return button;
}

/** 注意書きの色ごとのアイコン */
const INFO_GLYPHS = { error: "", warn: "", info: "" } as const;

/**
 * アイコン付きの注意書き (Fluent の InfoBar) を作る
 *
 * @param tone - 色とアイコン
 * @param body - 文言、または中身にする要素
 */
export function infoBar(tone: keyof typeof INFO_GLYPHS, body: string | Node): HTMLDivElement {
  const node = document.createElement("div");
  node.className = "info-bar";
  node.dataset["tone"] = tone;
  const content = document.createElement("span");
  content.append(body);
  const icon = glyph(INFO_GLYPHS[tone]);
  icon.classList.add("info-glyph");
  node.append(icon, content);
  return node;
}
