import { afterEach, describe, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { startBlocksServer, type BlocksServer } from "../src/server";

let server: BlocksServer | null = null;
let tempDir: string | null = null;

afterEach(() => {
  if (server) {
    server.stop(true);
    server = null;
  }
  if (tempDir) {
    fs.rmSync(tempDir, { recursive: true, force: true });
    tempDir = null;
  }
});

describe("blocks server + SSE", () => {
  test("enforces auth and streams live updates on JSONL append", async () => {
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    tempDir = fs.mkdtempSync(path.join(cacheBase, "sse-test-"));
    const ledgerFile = path.join(tempDir, "ledger.jsonl");
    fs.writeFileSync(
      ledgerFile,
      JSON.stringify({
        v: 1,
        ts: 1795500000000,
        dur_ms: 10,
        exit: 0,
        cmd: "echo first",
        block: "block:01",
        session: "session:01",
      }) + "\n",
      "utf8",
    );

    server = await startBlocksServer({
      session: "session:01",
      origin: "block:01",
      ledgerPath: ledgerFile,
      pollMs: 50,
    });

    const unauthRes = await fetch(`${server.origin}/api/blocks`);
    expect(unauthRes.status).toBe(401);

    const noPanelRes = await fetch(`${server.origin}/api/blocks`, {
      headers: { "X-Rex-Token": server.token },
    });
    expect(noPanelRes.status).toBe(403);

    const okRes = await fetch(`${server.origin}/api/blocks`, {
      headers: { "X-Rex-Token": server.token, "X-Rex-Panel": "1" },
    });
    expect(okRes.status).toBe(200);
    expect(okRes.headers.get("X-Frame-Options")).toBe("DENY");
    const initial = (await okRes.json()) as { blocks: { cmd: string }[] };
    expect(initial.blocks.map((b) => b.cmd)).toEqual(["echo first"]);

    const sseRes = await fetch(`${server.origin}/api/events?token=${server.token}`);
    expect(sseRes.status).toBe(200);
    const reader = sseRes.body!.getReader();
    const decoder = new TextDecoder();

    let buffer = "";
    const readEvent = async () => {
      while (!buffer.includes("\n\n")) {
        const { done, value } = await reader.read();
        if (done) throw new Error("SSE stream closed unexpectedly");
        buffer += decoder.decode(value, { stream: true });
      }
      const idx = buffer.indexOf("\n\n");
      const frame = buffer.slice(0, idx);
      buffer = buffer.slice(idx + 2);
      const line = frame.split("\n").find((l) => l.startsWith("data: "));
      return JSON.parse(line!.slice(6)) as { blocks: { cmd: string }[] };
    };

    const firstEv = await readEvent();
    expect(firstEv.blocks.map((b) => b.cmd)).toEqual(["echo first"]);

    fs.appendFileSync(
      ledgerFile,
      JSON.stringify({
        v: 1,
        ts: 1795500001000,
        dur_ms: 20,
        exit: 0,
        cmd: "echo second",
        block: "block:01",
        session: "session:01",
      }) + "\n",
      "utf8",
    );

    const secondEv = await readEvent();
    expect(secondEv.blocks.map((b) => b.cmd)).toEqual(["echo first", "echo second"]);

    await reader.cancel();
  });
});
