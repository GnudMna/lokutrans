// 画面が送る IPC の操作のテスト
//
// `test/fixtures/ipc-messages.json` は画面が送る操作の見本で、Rust 側 (`src/webui/ipc.rs`) のテストも同じ見本を `UiMessage` として読む
// ここでは `call` の JSON と、ソースの `call` / `act` の呼び出しがすべて見本に載っていること (名前と引数の組) を確かめる

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { call, connect } from "../src/bridge.ts";

// ======================================================================
// 補助
// ======================================================================

type Sample = Record<string, unknown> & { cmd: string };

const SRC = new URL("../src/", import.meta.url);
const samples = JSON.parse(readFileSync(new URL("fixtures/ipc-messages.json", import.meta.url), "utf8")) as Sample[];

/** ソースから見つけた操作の名前と引数名 */
function sentCommands(): Map<string, string> {
  const found = new Map<string, string>();
  const pattern = /\b(?:call|act)\(\s*"(\w+)"\s*(?:,\s*\{([^}]*)\})?/g;
  for (const file of readdirSync(SRC).filter((name) => name.endsWith(".ts") && name !== "bridge.ts")) {
    const text = readFileSync(new URL(file, SRC), "utf8");
    for (const match of text.matchAll(pattern)) {
      const keys = (match[2] ?? "")
        .split(",")
        .map((part) => part.split(":")[0]?.trim() ?? "")
        .filter((key) => key !== "")
        .sort();
      found.set(match[1] ?? "", keys.join(","));
    }
  }
  // `connect` が読み込み完了として送る
  found.set("ready", "");
  return found;
}

/** `window.ipc` を差し替え、`call` が送った文字列を集める */
function captureIpc(): string[] {
  const sent: string[] = [];
  Object.assign(globalThis, { window: { ipc: { postMessage: (message: string) => sent.push(message) } } });
  return sent;
}

// ======================================================================
// テスト
// ======================================================================

describe("call", () => {
  it("操作の名前を cmd にして、引数を同じ階層へ並べた JSON を送る", () => {
    const sent = captureIpc();
    call("pick_files");
    call("translate_files", { fresh: true });
    call("set_beam_size", { beamSize: 6 });
    assert.deepEqual(
      sent.map((message) => JSON.parse(message) as unknown),
      [{ cmd: "pick_files" }, { cmd: "translate_files", fresh: true }, { cmd: "set_beam_size", beamSize: 6 }],
    );
  });

  it("引数に cmd があっても操作の名前を上書きさせない", () => {
    const sent = captureIpc();
    call("x", { cmd: "y", fresh: true });
    assert.deepEqual(
      sent.map((message) => JSON.parse(message) as unknown),
      [{ cmd: "x", fresh: true }],
    );
  });
});

describe("connect", () => {
  it("受け口を置いて読み込み完了を送り、届いた状態を描画へ渡す", () => {
    const sent = captureIpc();
    const rendered: unknown[] = [];
    connect("ready", (state) => rendered.push(state));
    assert.deepEqual(
      sent.map((message) => JSON.parse(message) as unknown),
      [{ cmd: "ready" }],
    );
    const receiver = (globalThis as unknown as { window: { lokutrans?: { receive(state: unknown): void } } }).window
      .lokutrans;
    receiver?.receive({ workspace: "text" });
    assert.deepEqual(rendered, [{ workspace: "text" }]);
  });
});

describe("見本 (ipc-messages.json)", () => {
  it("操作の名前が重ならない", () => {
    const names = samples.map((sample) => sample.cmd);
    assert.equal(new Set(names).size, names.length);
  });

  it("ソースが送るすべての操作が、同じ引数名で載っている", () => {
    const byName = new Map(
      samples.map((sample) => [
        sample.cmd,
        Object.keys(sample)
          .filter((key) => key !== "cmd")
          .sort()
          .join(","),
      ]),
    );
    for (const [name, keys] of sentCommands()) {
      assert.ok(byName.has(name), `見本に ${name} がありません`);
      assert.equal(byName.get(name), keys, `${name} の引数名が見本と違います`);
    }
  });

  it("見本にあってソースから送られない操作は、動的に送るものだけ", () => {
    const sent = sentCommands();
    const unused = samples.map((sample) => sample.cmd).filter((name) => !sent.has(name));
    assert.deepEqual(unused, []);
  });
});
