// @ts-check
// 画面 (ui/) の Stylelint 設定

/** @type {import("stylelint").Config} */
export default {
  extends: ["stylelint-config-standard"],
  ignoreFiles: ["dist/**", "node_modules/**"],
  rules: {
    // :hover:not(:disabled) の後に :disabled を書く状態別の並びを崩さないと満たせず、見た目の上書き順を壊しかねない
    "no-descending-specificity": null,
  },
};
