// @ts-check
// package-lock.json に載る依存のライセンスが許可リスト内かを確かめる
//
// deny.toml と同じくパーミッシブなライセンスだけを許す。開発用の依存 (dev) も配布物には入らないが、
// 同じ方針で確かめる。依存を足さずに済むよう、ロックファイルの `license` 欄だけを読む

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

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

const lockPath = fileURLToPath(new URL("../package-lock.json", import.meta.url));
const lock = JSON.parse(readFileSync(lockPath, "utf8"));
const violations = [];
for (const [path, entry] of Object.entries(lock.packages ?? {})) {
  if (path === "") {
    continue;
  }
  const license = typeof entry.license === "string" ? entry.license : "";
  if (!license || !allowed(license)) {
    violations.push(`${path.replace(/^node_modules\//, "")}@${entry.version}: ${license || "(不明)"}`);
  }
}

if (violations.length > 0) {
  console.error("エラー: 許可していないライセンスの npm 依存があります");
  for (const line of violations) {
    console.error(`  ${line}`);
  }
  process.exit(1);
}
console.log(`npm 依存のライセンスを確認しました (${Object.keys(lock.packages).length - 1} 件)`);
