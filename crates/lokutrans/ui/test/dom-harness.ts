// 画面の DOM のテストの土台
//
// `index.html` を happy-dom へ読み込み、`window` / `document` を差し替えてから画面のモジュールを読み込めるようにする
// 画面のモジュールは読み込み時に要素を引くため、`installDom` を呼んだあとに動的 import する
// `node --test` はファイルごとに別のプロセスで動くので、グローバルの差し替えは他のテストへ漏れない

import { readFileSync } from "node:fs";

import { Window } from "happy-dom";

/** `window.ipc.postMessage` へ送られた操作 */
export interface SentMessage {
  cmd: string;
  [key: string]: unknown;
}

/** 組み立てた DOM */
export interface Dom {
  window: Window;
  document: Document;
  /** これまでに画面が送った操作 (古い順) */
  sent: SentMessage[];
  /** 状態の受け口 (`window.lokutrans.receive`) へ状態を渡す */
  receive(state: unknown): void;
}

/**
 * `index.html` から DOM を組み立て、グローバルへ置く
 *
 * @returns 組み立てた DOM と、送られた操作の記録
 */
export function installDom(): Dom {
  const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
  const window = new Window({ url: "http://lokutrans.localhost/index.html" });
  window.document.write(html);
  const sent: SentMessage[] = [];
  Object.assign(window, {
    ipc: { postMessage: (message: string) => sent.push(JSON.parse(message) as SentMessage) },
  });
  Object.assign(globalThis, { window, document: window.document });
  return {
    window,
    document: window.document as unknown as Document,
    sent,
    receive(state) {
      (window as unknown as { lokutrans?: { receive(state: unknown): void } }).lokutrans?.receive(state);
    },
  };
}

/**
 * id から要素を引く
 *
 * @param dom - 組み立てた DOM
 * @param id - 探す要素の id
 * @throws 要素が無い場合
 */
export function byId<T extends Element = HTMLElement>(dom: Dom, id: string): T {
  const found = dom.document.getElementById(id);
  if (!found) {
    throw new Error(`#${id} がありません`);
  }
  return found as unknown as T;
}

/**
 * 要素へイベントを起こす
 *
 * @param dom - 組み立てた DOM
 * @param target - イベントを受ける要素
 * @param type - イベントの種類 (`input` / `change` など)
 */
export function fire(dom: Dom, target: Element, type: string) {
  target.dispatchEvent(new dom.window.Event(type, { bubbles: true }) as unknown as Event);
}

/** `press` に渡せるキーの指定 */
export interface KeyInit {
  key?: string;
  code?: string;
  ctrlKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  isComposing?: boolean;
}

/**
 * キーを押し、既定の動作を止められたかを返す
 *
 * @param dom - 組み立てた DOM
 * @param target - イベントを起こす先 (`document` や `window`)
 * @param init - 押すキー
 * @returns `preventDefault` された場合は `true`
 */
export function press(dom: Dom, target: EventTarget, init: KeyInit): boolean {
  const event = new dom.window.KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event as unknown as Event);
  return event.defaultPrevented;
}
