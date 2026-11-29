// 画面のテストで使う状態の見本
//
// `generated/` の型を満たす最小の状態を返し、テストごとに必要な項目だけを上書きする

import type { FileView } from "../src/state.ts";

/** ファイル翻訳の操作ボタンの状態 */
export const action = (overrides: Partial<FileView["mainAction"]> = {}): FileView["mainAction"] => ({
  label: "翻訳する",
  hint: "選んだファイルを訳します",
  enabled: true,
  disabledReason: null,
  ...overrides,
});

/** ファイル翻訳の画面の状態 (ファイル未選択) */
export const fileView = (overrides: Partial<FileView> = {}): FileView => ({
  phase: "idle",
  dropHover: false,
  rows: [],
  commonDir: null,
  direction: "en-ja",
  directionOptions: [
    { value: "en-ja", label: "英語→日本語", description: "英日" },
    { value: "ja-en", label: "日本語→英語", description: null },
  ],
  layout: "translated",
  layoutOptions: [
    { value: "translated", label: "訳文のみ", description: null },
    { value: "side-by-side", label: "対訳", description: null },
  ],
  output: "beside-input",
  outputOptions: [
    { value: "beside-input", label: "入力の隣", description: null },
    { value: "ask", label: "指定したフォルダ", description: null },
  ],
  outputDir: null,
  plan: null,
  progress: null,
  results: [],
  mainAction: action(),
  freshAction: null,
  canClear: false,
  formatDetailsLabel: "対応形式",
  formatDetails: "txt / docx",
  ...overrides,
});
