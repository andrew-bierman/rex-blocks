import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseCliArgs } from "../src/cli";
import { LedgerWatcher } from "../src/ledger";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function tmpDir(): string {
  return fs.mkdtempSync(path.join(process.env.TMPDIR ?? os.tmpdir(), "rbw-"));
}

async function until(cond: () => boolean, ms: number): Promise<boolean> {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (cond()) return true;
    await sleep(20);
  }
  return cond();
}

describe("LedgerWatcher follows the file it was pointed at", () => {
  test("a file replaced by rename keeps notifying without waiting for the poll", async () => {
    const dir = tmpDir();
    const file = path.join(dir, "ledger.jsonl");
    fs.writeFileSync(file, "a\n");
    let calls = 0;
    // The poll never fires inside this test: only fs.watch can wake it.
    const watcher = new LedgerWatcher(file, () => (calls += 1), 60_000);
    try {
      fs.writeFileSync(file + ".new", "b\n");
      fs.renameSync(file + ".new", file);
      await sleep(250);
      calls = 0;
      fs.appendFileSync(file, "c\n");
      expect(await until(() => calls > 0, 1500)).toBe(true);
    } finally {
      watcher.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test("a file deleted and recreated keeps notifying", async () => {
    const dir = tmpDir();
    const file = path.join(dir, "ledger.jsonl");
    fs.writeFileSync(file, "a\n");
    let calls = 0;
    const watcher = new LedgerWatcher(file, () => (calls += 1), 60_000);
    try {
      fs.rmSync(file);
      await sleep(100);
      fs.writeFileSync(file, "b\n");
      await sleep(250);
      calls = 0;
      fs.appendFileSync(file, "c\n");
      expect(await until(() => calls > 0, 1500)).toBe(true);
    } finally {
      watcher.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test("a watched directory that is removed and recreated is watched again", async () => {
    const parent = tmpDir();
    const dir = path.join(parent, "ledger");
    fs.mkdirSync(dir);
    const watcher = new LedgerWatcher(dir, () => {}, 100);
    const inner = () => (watcher as unknown as { watcher: fs.FSWatcher | null }).watcher;
    try {
      const first = inner();
      expect(first).not.toBeNull();
      fs.rmSync(dir, { recursive: true });
      await sleep(250);
      fs.mkdirSync(dir);
      // The poll tick notices there is no watcher and sets one up.
      expect(await until(() => inner() !== null && inner() !== first, 1500)).toBe(true);
    } finally {
      watcher.close();
      fs.rmSync(parent, { recursive: true, force: true });
    }
  });
});

describe("startBlocksServer", () => {
  test("a failed bind does not leave the watcher's timers keeping the process alive", async () => {
    const dir = tmpDir();
    const script = path.join(dir, "probe.ts");
    const server = path.resolve(import.meta.dir, "../src/server.ts");
    fs.writeFileSync(
      script,
      `import { startBlocksServer } from ${JSON.stringify(server)};
const busy = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => new Response("x") });
let failed = false;
try {
  await startBlocksServer({ session: "s", origin: "o", ledgerPath: ${JSON.stringify(dir)}, port: busy.port, pollMs: 50 });
} catch {
  failed = true;
}
busy.stop(true);
console.log(failed ? "bind-failed" : "bound");
`,
    );
    const proc = Bun.spawn([process.execPath, script], { stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => proc.kill(), 5000);
    try {
      const out = await new Response(proc.stdout).text();
      const code = await proc.exited;
      expect(out.trim()).toBe("bind-failed");
      // A killed (hung) process exits with a signal code.
      expect(code).toBe(0);
    } finally {
      clearTimeout(timer);
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("option values", () => {
  const base = ["serve", "--session", "S", "--origin", "B"];
  test("a flag is not taken as the value of the option before it", () => {
    for (const opt of ["--session", "--origin", "--ledger", "--theme", "--port"]) {
      const argv = ["serve", opt, "--transparent", "--session", "S", "--origin", "B"];
      expect(() => parseCliArgs(argv), opt).toThrow(new RegExp(`${opt} requires`));
    }
  });
  test("an ordinary value that merely contains dashes is kept", () => {
    expect(parseCliArgs([...base, "--theme", "tokyo-night"]).theme).toBe("tokyo-night");
    expect(parseCliArgs([...base, "--ledger", "./-x"]).ledger).toBe("./-x");
  });
});
