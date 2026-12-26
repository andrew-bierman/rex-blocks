import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseCliArgs } from "../src/cli";
import { LedgerWatcher } from "../src/ledger";

describe("LedgerWatcher", () => {
  test("a watcher error does not throw out of the event emitter", () => {
    const dir = fs.mkdtempSync(path.join(process.env.TMPDIR ?? os.tmpdir(), "rbw-"));
    const watcher = new LedgerWatcher(dir, () => {}, 60_000);
    try {
      const inner = (watcher as unknown as { watcher: fs.FSWatcher | null }).watcher;
      expect(inner).not.toBeNull();
      // inotify limits and a removed directory surface as an `error` event; without a
      // listener, EventEmitter throws it as an uncaught exception and kills the server.
      expect(() => inner!.emit("error", new Error("ENOSPC"))).not.toThrow();
    } finally {
      watcher.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("--port validation", () => {
  const base = ["serve", "--session", "S", "--origin", "B", "--port"];
  test("rejects values that are not plain decimal integers", () => {
    for (const bad of ["", " ", "1e3", "0x10", "+80", "8 0"]) {
      expect(() => parseCliArgs([...base, bad]), JSON.stringify(bad)).toThrow(/Invalid port/);
    }
  });
  test("accepts plain decimal ports", () => {
    expect(parseCliArgs([...base, "0"]).port).toBe(0);
    expect(parseCliArgs([...base, "8080"]).port).toBe(8080);
    expect(() => parseCliArgs([...base, "65536"])).toThrow(/Invalid port/);
  });
});
