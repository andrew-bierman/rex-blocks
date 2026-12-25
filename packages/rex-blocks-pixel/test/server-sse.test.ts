import { afterEach, describe, expect, test } from "bun:test";
import fs from "node:fs";
import net from "node:net";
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

  const makeLedger = (rows: object[]) => {
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    tempDir = fs.mkdtempSync(path.join(cacheBase, "sse-test-"));
    const file = path.join(tempDir, "ledger.jsonl");
    fs.writeFileSync(file, rows.map((r) => JSON.stringify(r) + "\n").join(""));
    return file;
  };
  const row = (id: string, snippet = "") => ({ v: 1, id, ts: 1000, cmd: id, block: "b", session: "s", snippet });

  test("two panels sharing a cookie jar both stay signed in", async () => {
    const options = { session: "s", origin: "b", ledgerPath: makeLedger([row("one")]) };
    server = await startBlocksServer(options);
    const other = await startBlocksServer(options);
    try {
      const jar = new Map<string, string>();
      for (const panel of [server, other]) {
        const page = await fetch(panel.url);
        expect(page.status).toBe(200);
        const [name, value] = page.headers.get("Set-Cookie")!.split(";")[0].split("=");
        jar.set(name, value);
      }
      const Cookie = [...jar].map(([k, v]) => `${k}=${v}`).join("; ");
      for (const panel of [server, other]) {
        expect((await fetch(`${panel.origin}/`, { headers: { Cookie } })).status).toBe(200);
        const api = await fetch(`${panel.origin}/api/blocks`, { headers: { Cookie, "X-Rex-Panel": "1" } });
        expect(api.status).toBe(200);
      }
    } finally {
      other.stop(true);
    }
  });

  test("a stalled client is sent the newest snapshot, not every one it missed", async () => {
    const bulk = Array.from({ length: 300 }, (_, i) => row(`bulk${i}`, "x".repeat(15_000)));
    const ledgerPath = makeLedger(bulk);
    server = await startBlocksServer({ session: "s", origin: "b", ledgerPath, pollMs: 20 });
    const socket = net.connect(server.port, "127.0.0.1");
    socket.pause();
    socket.write(`GET /api/events?token=${server.token} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`);
    await Bun.sleep(300);
    const appended = 20;
    for (let i = 0; i < appended; i += 1) {
      fs.appendFileSync(ledgerPath, JSON.stringify(row(`late${i}`)) + "\n");
      await Bun.sleep(80);
    }
    let received = "";
    socket.on("data", (data) => {
      received += data.toString("latin1");
    });
    socket.resume();
    const deadline = Date.now() + 10_000;
    while (!received.includes(`"late${appended - 1}"`) && Date.now() < deadline) await Bun.sleep(50);
    socket.destroy();
    expect(received).toContain(`"late${appended - 1}"`);
    expect(received.split("data: {").length - 1).toBeLessThan(appended / 2);
  }, 30_000);
});
