// 翻訳ウィンドウ (`main.ts`) の状態に依存する判定
//
// DOM にも `call` にも触れない純粋な関数だけを置き、`test/` から `node --test` で検査する
// Node の型の除去で直接読み込むため、ここからの import は `import type` だけにする

import type { ViewState, WorkspaceMode } from "./state.ts";

// ======================================================================
// キー操作
// ======================================================================

/** キー操作で行う操作。`null` は何もしない (既定の動作に任せる) */
export type KeyAction = "translate" | "cancelTranslate" | "copyOutput" | "translateFiles" | "cancelFiles" | null;

/** 判定に使う `KeyboardEvent` のプロパティ */
export type KeyInput = Pick<KeyboardEvent, "altKey" | "code" | "ctrlKey" | "isComposing" | "key" | "shiftKey">;

/**
 * 押されたキーから行う操作を決める
 *
 * @param state - 直前に描いた状態。まだ届いていなければ `null`
 * @returns 行う操作。`"cancelFiles"` は取り消せたときだけ既定の動作を止める
 */
export function keyAction(state: Pick<ViewState, "translating" | "workspace"> | null, key: KeyInput): KeyAction {
  // IME の変換確定の Enter・Escape を操作として扱わない
  if (key.isComposing) {
    return null;
  }
  const ctrlEnter = key.ctrlKey && !key.shiftKey && !key.altKey && key.key === "Enter";
  const workspace: WorkspaceMode | undefined = state?.workspace;
  if (workspace === "file") {
    if (ctrlEnter) {
      return "translateFiles";
    }
    return key.key === "Escape" ? "cancelFiles" : null;
  }
  if (workspace !== "text") {
    return null;
  }
  if (ctrlEnter) {
    return "translate";
  }
  if (key.key === "Escape" && state?.translating === true) {
    return "cancelTranslate";
  }
  // 配列に依らず物理キーで判定する
  if (key.ctrlKey && key.shiftKey && !key.altKey && key.code === "KeyC") {
    return "copyOutput";
  }
  return null;
}

// ======================================================================
// 入力欄
// ======================================================================

/**
 * 入力欄へ反映するバックエンドの書き換えを返す
 *
 * @remarks
 * 入力欄は利用者が打っている最中なので、書き換え回数 (`inputRev`) が進んだときだけ上書きする。
 * 回数が進んでも `input` が `null` なら、まだ反映せずに次の状態を待つ
 *
 * @param appliedRev - 入力欄へ最後に反映した書き換え回数
 * @returns 反映する文字列と書き換え回数。反映しない場合は `null`
 */
export function pendingInput(
  state: Pick<ViewState, "input" | "inputRev">,
  appliedRev: number,
): { text: string; rev: number } | null {
  if (state.inputRev === appliedRev || state.input === null) {
    return null;
  }
  return { text: state.input, rev: state.inputRev };
}

/**
 * 出力欄へ反映するバックエンドの書き換えを返す
 *
 * @remarks
 * 書き換え回数 (`outputRev`) が進んだときだけ `output` が届く。`null` なら前の内容のまま
 *
 * @param state - 届いた状態
 * @param appliedRev - 出力欄へ最後に反映した書き換え回数
 * @returns 反映する文字列と書き換え回数。反映しない場合は `null`
 */
export function pendingOutput(
  state: Pick<ViewState, "output" | "outputRev">,
  appliedRev: number,
): { text: string; rev: number } | null {
  if (state.outputRev === appliedRev || state.output === null) {
    return null;
  }
  return { text: state.output, rev: state.outputRev };
}
