// @ts-check
// pnpm でインストール済みの依存のライセンスが許可リスト内かを確かめる (`pnpm licenses list`)
//
// deny.toml と同じくパーミッシブなライセンスだけを許す。開発用の依存 (dev) も配布物には入らないが、
// 同じ方針で確かめる。依存を足さずに済むよう、pnpm の出力だけを読む。事前に `pnpm install` が要る
// `pnpm licenses list` はワークスペース全体 (リポジトリ直下の検査用の依存を含む) を返す

import { execFileSync } from "node:child_process";

const ALLOWED = new Set([
  "0BSD",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BlueOak-1.0.0",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MIT-0",
  "PSF-2.0",
  "Unicode-3.0",
  "Zlib",
]);

/**
 * SPDX 式の各ライセンスが許可リストにあるか (OR はどれか、AND はすべて)
 *
 * @param {string} expression
 * @returns {boolean}
 */
function allowed(expression) {
  const normalized = expression.replace(/[()]/g, " ").trim();
  return normalized
    .split(/\s+OR\s+/)
    .some((alternative) => alternative.split(/\s+AND\s+/).every((id) => ALLOWED.has(id.trim())));
}

// `pnpm run` が渡す npm_execpath から pnpm を起動する。JS (corepack・npm 版) は node で、実行ファイル
// (winget 版の pnpm.exe) はそのまま起動する。.cmd を介さず shell も使わない
const pnpmPath = process.env["npm_execpath"];
if (!pnpmPath) {
  console.error("エラー: pnpm 経由で実行してください (pnpm run licenses)");
  process.exit(1);
}
const args = ["licenses", "list", "--json"];
const isScript = /\.[cm]?js$/i.test(pnpmPath);
const output = execFileSync(isScript ? process.execPath : pnpmPath, isScript ? [pnpmPath, ...args] : args, {
  encoding: "utf8",
  maxBuffer: 64 * 1024 * 1024,
});
/** @type {Record<string, { name: string, versions: string[] }[]>} */
const byLicense = JSON.parse(output);
const violations = [];
let count = 0;
for (const [license, packages] of Object.entries(byLicense)) {
  for (const pkg of packages) {
    count += pkg.versions.length;
    if (!license || !allowed(license)) {
      violations.push(`${pkg.name}@${pkg.versions.join(",")}: ${license || "(不明)"}`);
    }
  }
}

if (violations.length > 0) {
  console.error("エラー: 許可していないライセンスの npm 依存があります");
  for (const line of violations) {
    console.error(`  ${line}`);
  }
  process.exit(1);
}
console.log(`npm 依存のライセンスを確認しました (${count} 件)`);
