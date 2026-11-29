// ファイル翻訳の画面 (`file.ts`) の状態に依存する判定
//
// DOM にも `call` にも触れない純粋な関数だけを置き、`test/` から `node --test` で検査する
// Node の型の除去で直接読み込むため、ここからの import は `import type` だけにする

import type { FileView } from "./state.ts";

/** 出力先フォルダの表示の調子 */
export type OutputDirTone = "warn" | "error" | "normal";

/** 出力先フォルダの表示の調子を決める。未選択は警告、選んだ先が無ければ異常 */
export function outputDirTone(dir: Pick<NonNullable<FileView["outputDir"]>, "missing" | "path">): OutputDirTone {
  if (dir.path === null) {
    return "warn";
  }
  return dir.missing ? "error" : "normal";
}

/** 一覧の追加ボタンの文言と説明。結果が出ていれば新しい翻訳として選び直す */
export function pickMoreLabel(hasResults: boolean): { text: string; title: string } {
  return hasResults
    ? { text: "ファイルを選び直す…", title: "新しい翻訳として選び直します。ドロップしても選び直せます" }
    : { text: "ファイルを追加…", title: "ここへドロップしても追加できます" };
}

/** 主ボタン (Ctrl+Enter) で翻訳を始められるか */
export function canTranslate(view: Pick<FileView, "mainAction"> | null): boolean {
  return view?.mainAction.enabled === true;
}

/** 訳している途中で、取り消せるか (取り消し中は押せない) */
export function canCancel(view: Pick<FileView, "phase"> | null): boolean {
  return view?.phase === "running";
}

/** 結果 1 件の見せ方。`caption` は文言だけを出す */
export type ResultKind = "done" | "failed" | "caption" | "none";

/** 結果 1 件を、どの見せ方で描くか決める */
export function resultKind(result: Pick<FileView["results"][number], "state" | "text">): ResultKind {
  if (result.state === "done" || result.state === "failed") {
    return result.state;
  }
  return result.text === null ? "none" : "caption";
}

/** 再開の注記。名前があれば先頭に付ける */
export function resumeNoteText(name: string | null, note: string): string {
  return name === null ? note : `${name}: ${note}`;
}

/**
 * 案内の説明を置く位置を決める
 *
 * @remarks
 * 案内の右端に揃え、画面の左右 8px の内側へ収める。下に収まらなければ案内の上に出す
 */
export function popoverPosition(
  anchor: Pick<DOMRect, "bottom" | "right" | "top">,
  pop: { width: number; height: number },
  viewport: { width: number; height: number },
): { left: number; top: number } {
  const left = Math.min(Math.max(8, anchor.right - pop.width), viewport.width - pop.width - 8);
  const below = anchor.bottom + 6;
  const top = below + pop.height > viewport.height - 8 ? Math.max(8, anchor.top - pop.height - 6) : below;
  return { left, top };
}
