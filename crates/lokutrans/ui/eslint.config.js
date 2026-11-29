// @ts-check
// 画面 (ui/) の ESLint 設定
//
// 型情報を使う typescript-eslint の strict / stylistic に、.claude/rules/typescript.md の規約を機械的に確かめるルールを足す
// 型検査は tsc が持つので、ここでは型で拾えない書き方の誤りと規約違反を扱う

import js from "@eslint/js";
import prettier from "eslint-config-prettier";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";

/** 画面のコードで使わない書き方 (.claude/rules/typescript.md の「書かないこと」) */
const RESTRICTED_SYNTAX = [
  { selector: "TSEnumDeclaration", message: "enum は使わず、文字列リテラルの union にする" },
  {
    selector: "MemberExpression[property.name=/^(innerHTML|outerHTML)$/]",
    message: "外部由来の文字列は textContent で入れる (CSP の前提)",
  },
  {
    selector: "CallExpression[callee.property.name='insertAdjacentHTML']",
    message: "要素は document.createElement で作る (CSP の前提)",
  },
];

export default defineConfig(
  { ignores: ["dist/", "node_modules/", "src/generated/"] },
  js.configs.recommended,
  {
    files: ["**/*.ts"],
    extends: [tseslint.configs.strictTypeChecked, tseslint.configs.stylisticTypeChecked],
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    rules: {
      eqeqeq: ["error", "always"],
      "no-console": "error",
      "no-restricted-syntax": ["error", ...RESTRICTED_SYNTAX],
      "no-var": "error",
      "prefer-const": "error",
      "sort-imports": ["error", { ignoreCase: true, ignoreDeclarationSort: true }],
      "@typescript-eslint/ban-ts-comment": "error",
      "@typescript-eslint/consistent-type-imports": "error",
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-non-null-assertion": "error",
      // 数値は表示用に埋め込む。それ以外 (オブジェクト・undefined など) は引き続き弾く
      "@typescript-eslint/restrict-template-expressions": ["error", { allowNumber: true }],
    },
  },
  {
    // DOM の取得は bridge.ts の element() に寄せる
    files: ["src/**/*.ts"],
    ignores: ["src/bridge.ts"],
    rules: {
      "no-restricted-properties": [
        "error",
        { object: "document", property: "getElementById", message: "bridge.ts の element(id) を使う" },
      ],
    },
  },
  {
    // bridge.ts の connect / element は、型を付ける境界として呼び出し側の指定を信じる設計
    files: ["src/bridge.ts"],
    rules: { "@typescript-eslint/no-unnecessary-type-parameters": "off" },
  },
  {
    // テストの土台の byId も、型を付ける境界として呼び出し側の指定を信じる設計
    files: ["test/dom-harness.ts"],
    rules: { "@typescript-eslint/no-unnecessary-type-parameters": "off" },
  },
  {
    // 選択範囲のコピー・全選択は execCommand だけが、クリップボードの権限なしで
    // フォーカス中の欄の選択をそのまま扱える
    files: ["src/context-menu.ts"],
    rules: { "@typescript-eslint/no-deprecated": "off" },
  },
  {
    // node:test の describe / it が返す Promise はテストランナーが待つ
    files: ["test/**/*.ts"],
    rules: {
      "@typescript-eslint/no-floating-promises": [
        "error",
        { allowForKnownSafeCalls: [{ from: "package", name: ["describe", "it"], package: "node:test" }] },
      ],
    },
  },
  {
    // Node で動かす開発用スクリプトは console で結果を出す
    files: ["scripts/**/*.mjs", "eslint.config.js"],
    languageOptions: {
      globals: { console: "readonly", process: "readonly", URL: "readonly" },
    },
  },
  // 整形は Prettier が持つので、衝突する ESLint のスタイル規則を切る (最後に置く)
  prettier,
);
