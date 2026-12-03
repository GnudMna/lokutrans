// 設定画面 (`settings.ts`) の状態に依存する判定
//
// DOM にも `call` にも触れない純粋な関数だけを置き、`test/` から `node --test` で検査する
// Node の型の除去で直接読み込むため、ここからの import は `import type` だけにする

import type { OptionView, SettingsView } from "./state.ts";

/** 修飾キーだけの押下 (割り当てるキーではない) */
const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "MetaLeft",
  "MetaRight",
]);

/** ホットキーの入力待ちで判定に使う `KeyboardEvent` のプロパティ */
export type CaptureKeyInput = Pick<KeyboardEvent, "altKey" | "code" | "ctrlKey" | "metaKey" | "repeat" | "shiftKey">;

/** 入力待ちの枠でキーが押されたときの操作 */
export type CaptureAction = { kind: "ignore" } | { kind: "cancel" } | { kind: "assign"; keys: string };

/**
 * 入力待ちの枠へ押されたキーから、行う操作を決める
 *
 * @remarks
 * 押されたキーは `KeyboardEvent.code` のまま `Ctrl+Alt+Shift+Win+<code>` の順につなぐ。
 * 修飾なしの Esc は取り消し、修飾キーだけの押下と押しっぱなしの繰り返しは無視する
 */
export function captureAction(key: CaptureKeyInput): CaptureAction {
  if (key.repeat || MODIFIER_CODES.has(key.code)) {
    return { kind: "ignore" };
  }
  const modifiers = key.ctrlKey || key.altKey || key.shiftKey || key.metaKey;
  if (key.code === "Escape" && !modifiers) {
    return { kind: "cancel" };
  }
  const parts = [
    ...(key.ctrlKey ? ["Ctrl"] : []),
    ...(key.altKey ? ["Alt"] : []),
    ...(key.shiftKey ? ["Shift"] : []),
    ...(key.metaKey ? ["Win"] : []),
    key.code,
  ];
  return { kind: "assign", keys: parts.join("+") };
}

/** 選んでいる値の説明を返す */
export function descriptionOf<T>(options: OptionView<T>[], value: T): string {
  return options.find((option) => option.value === value)?.description ?? "";
}

/** 「通知に訳文を含める」は通知する設定に従う子の項目なので、親がオフなら押せない */
export function notifyTextDisabled(view: Pick<SettingsView, "toggles">): boolean {
  return !view.toggles.find((row) => row.toggle === "notifyHidden")?.enabled;
}

/** 更新を適用するボタンのツールチップ。適用できる版が無ければ空 */
export function applyUpdateTitle(view: Pick<SettingsView, "update" | "applyBlocker">): string {
  if (view.update.available === null) {
    return "";
  }
  return (
    view.applyBlocker ??
    `v${view.update.available} をダウンロードし、署名と SHA-256 を検証してから適用します。適用後はアプリを終了します`
  );
}
