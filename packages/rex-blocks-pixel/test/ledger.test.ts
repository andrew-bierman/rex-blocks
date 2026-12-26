import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ledgerFingerprint, parseLedgerLine, readLedgerSnapshot, stripAnsiAndControl } from "../src/ledger";
import { snapshotSignature } from "../src/server";

const REPO_ROOT = path.resolve(import.meta.dir, "../../..");
const LEGACY_FIXTURE = path.join(REPO_ROOT, "fixtures", "ledger.jsonl");
const HOOK_FIXTURE = path.join(REPO_ROOT, "fixtures", "hook-ledger");

describe("ledger reader", () => {
  test("reads legacy fixture, drops junk/malformed/other-pane, counts skipped", () => {
    const snap = readLedgerSnapshot(LEGACY_FIXTURE, "session:01", "block:01-origin");
    expect(snap.blocks.length).toBe(7);
    expect(snap.skipped).toBe(1);
    expect(snap.blocks[0].cmd).toBe("git status");
    expect(snap.blocks[1].exit).toBe(101);
    expect(snap.blocks[1].durMs).toBe(4500);
    expect(snap.blocks[2].actor).toBe("agent");
    expect(snap.blocks[6].cmd).toBe("echo done");
  });

  test("reads v1 hook fixture directory", () => {
    const snap = readLedgerSnapshot(HOOK_FIXTURE, "session:01", "block:01-origin");
    expect(snap.blocks.length).toBe(6);
    expect(snap.blocks[0].cmd).toBe("echo yesterday");
    expect(snap.blocks.some((b) => b.cmd === "echo hello")).toBe(true);
    expect(snap.blocks[0].actor).toBe("agent");
    expect(snap.blocks[0].durMs).toBe(1);
    expect(snap.blocks[0].ts).toBeLessThan(1e11);
  });

  test("hides the same shell plumbing as the TUI", () => {
    const status = (cmd: string) =>
      parseLedgerLine(JSON.stringify({ ts: 1, cmd, rex_block: "b" })).status;
    expect(status("  __rl_precmd")).toBe("junk");
    expect(status(" ")).toBe("junk");
    expect(status("ls")).toBe("entry");
  });

  test("fingerprint changes only when a file does", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "rbp-fp-"));
    const file = path.join(dir, "2026-12-24.jsonl");
    try {
      const none = ledgerFingerprint(dir);
      fs.writeFileSync(file, "{}\n");
      const one = ledgerFingerprint(dir);
      expect(one).not.toBe(none);
      expect(ledgerFingerprint(dir)).toBe(one);
      fs.appendFileSync(file, "{}\n");
      expect(ledgerFingerprint(dir)).not.toBe(one);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test("strips ANSI and control characters from snippets", () => {
    const cleaned = stripAnsiAndControl("\x1b[31merror\x1b[0m\x07\tok\nline2");
    expect(cleaned.text).toBe("error\tok\nline2");
    expect(cleaned.truncated).toBe(false);
  });

  test("rejects unsupported v/kind and recovers embedded JSON", () => {
    expect(parseLedgerLine('{"v":2,"ts":1,"cmd":"ls","block":"b"}').status).toBe("skip");
    expect(parseLedgerLine('{"v":1,"kind":"other","ts":1,"cmd":"ls","block":"b"}').status).toBe("skip");

    const recovered = parseLedgerLine('{"ts":1,"cmd":"cra{"v":1,"ts":1795500000000,"cmd":"pwd","block":"b"}');
    expect(recovered.status).toBe("entry");
    if (recovered.status === "entry") {
      expect(recovered.recoveredSkipped).toBe(1);
      expect(recovered.entry.cmd).toBe("pwd");
    }
  });

  test("deduplicates by id and filters by session", () => {
    const base = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(base, { recursive: true });
    const dir = fs.mkdtempSync(path.join(base, "ledger-dedup-"));
    try {
      const file = path.join(dir, "test.jsonl");
      fs.writeFileSync(
        file,
        [
          JSON.stringify({ id: "k1", ts: 10, cmd: "echo 1", block: "b1", session: "s1" }),
          JSON.stringify({ id: "k1", ts: 10, end: 11, exit: 0, cmd: "echo 1", block: "b1", session: "s1" }),
          JSON.stringify({ id: "k2", ts: 11, cmd: "echo other", block: "b1", session: "s2" }),
        ].join("\n") + "\n",
        "utf8",
      );
      const snap = readLedgerSnapshot(file, "s1", "b1");
      expect(snap.blocks.length).toBe(1);
      expect(snap.blocks[0].id).toBe("k1");
      expect(snap.blocks[0].exit).toBe(0);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test("flags commands the hook truncated", () => {
    const cut = parseLedgerLine('{"v":1,"ts":1795500000000,"cmd":"rm -rf /tm","block":"b","trunc":true}');
    const whole = parseLedgerLine('{"v":1,"ts":1795500000000,"cmd":"ls","block":"b"}');
    expect(cut.status === "entry" && cut.entry.cmdTruncated).toBe(true);
    expect(whole.status === "entry" && whole.entry.cmdTruncated).toBe(false);
  });

  test("a directory named like a day file is ignored, not read", () => {
    const base = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(base, { recursive: true });
    const dir = fs.mkdtempSync(path.join(base, "ledger-eisdir-"));
    try {
      fs.mkdirSync(path.join(dir, "2026-12-01.jsonl"));
      fs.writeFileSync(
        path.join(dir, "2026-12-02.jsonl"),
        JSON.stringify({ id: "k1", ts: 10, cmd: "echo 1", block: "b1" }) + "\n",
      );
      const snap = readLedgerSnapshot(dir, "s1", "b1");
      expect(snap.blocks.map((b) => b.cmd)).toEqual(["echo 1"]);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  test("signature changes when an earlier block completes", () => {
    const row = (extra: object) =>
      parseLedgerLine(JSON.stringify({ ts: 10, cmd: "sleep 1", block: "b1", ...extra }));
    const blocks = (first: object) =>
      [row({ id: "k1", ...first }), row({ id: "k2", ts: 11 })].flatMap((r) =>
        r.status === "entry" ? [r.entry] : [],
      );
    const snap = (first: object) => ({
      session: "s1",
      origin: "b1",
      blocks: blocks(first),
      skipped: 0,
      olderHistoryNotLoaded: false,
      unreadable: 0,
    });
    const running = snapshotSignature(snap({}));
    expect(snapshotSignature(snap({}))).toBe(running);
    expect(snapshotSignature(snap({ end: 12, exit: 0 }))).not.toBe(running);
  });

  const row = (id: string, ts: number) =>
    JSON.stringify({ v: 1, id, ts, exit: 0, cmd: id, block: "b", session: "s" }) + "\n";
  const withLedger = (run: (commands: string, ids: () => string[]) => void) => {
    const base = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(base, { recursive: true });
    const dir = fs.mkdtempSync(path.join(base, "ledger-dir-"));
    const commands = path.join(dir, "commands");
    fs.mkdirSync(commands);
    try {
      run(commands, () => readLedgerSnapshot(dir, "s", "b").blocks.map((b) => b.id));
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  };

  test("orders rows from overlapping day files by time", () => {
    withLedger((commands, ids) => {
      fs.writeFileSync(path.join(commands, "2026-12-24.jsonl"), row("first", 1000) + row("late", 1005));
      fs.writeFileSync(path.join(commands, "2026-12-25.jsonl"), row("second", 1001) + row("third", 1002));
      expect(ids()).toEqual(["first", "second", "third", "late"]);
    });
  });

  test("orders one file by time: a nested shell's own row is written last", () => {
    withLedger((commands, ids) => {
      fs.writeFileSync(path.join(commands, "2026-12-24.jsonl"), row("inner", 1001) + row("bash", 1000));
      expect(ids()).toEqual(["bash", "inner"]);
    });
  });

  test("a cut between two lines keeps the second", () => {
    withLedger((commands, ids) => {
      const size = 64 * 1024;
      const line = (i: number) => {
        const obj = { v: 1, id: `r${i}`, ts: 1000 + i, cmd: "x", block: "b", session: "s", pad: "" };
        obj.pad = "p".repeat(size - 1 - JSON.stringify(obj).length);
        return JSON.stringify(obj) + "\n";
      };
      fs.writeFileSync(path.join(commands, "1.jsonl"), Array.from({ length: 130 }, (_, i) => line(i)).join(""));
      expect(ids().length).toBe(128);
    });
  });

  test.skipIf(process.getuid?.() === 0)("an unreadable day file is counted and hides no other", () => {
    withLedger((commands, ids) => {
      const locked = path.join(commands, "2026-12-25.jsonl");
      fs.writeFileSync(path.join(commands, "2026-12-24.jsonl"), row("readable", 1000));
      fs.writeFileSync(locked, row("locked", 1001));
      fs.chmodSync(locked, 0);
      const before = ledgerFingerprint(path.dirname(commands));
      expect(ids()).toEqual(["readable"]);
      expect(readLedgerSnapshot(path.dirname(commands), "s", "b").unreadable).toBe(1);
      fs.chmodSync(locked, 0o600);
      expect(ledgerFingerprint(path.dirname(commands))).not.toBe(before);
      expect(ids()).toEqual(["readable", "locked"]);
    });
  });

  test("snippets show hidden and reordering characters, as in the TUI", () => {
    const text = (s: string) => stripAnsiAndControl(s).text;
    expect(text("a\u202eb\u200bc\u3164d\u{e0100}e")).toBe("a\ufffdb\ufffdc\ufffdd\ufffde");
    expect(text("a\u0085\u009bb")).toBe("ab");
    expect(text("\u{1f468}\u200d\u{1f4bb} \u26a0\ufe0f")).toBe("\u{1f468}\u200d\u{1f4bb} \u26a0\ufe0f");
  });

  test("strips the escape sequences real programs print", () => {
    const text = (s: string) => stripAnsiAndControl(s).text;
    expect(text("\x1b[1mbold\x1b(B\x1b[m done")).toBe("bold done");
    expect(text("\x1b[4:3mcurly\x1b[0m")).toBe("curly");
    expect(text("\x1bP1$r0m\x1b\\after")).toBe("after");
    expect(text("\x1b7saved\x1b8 \x1b[>4;1mkeys\x1b=x")).toBe("saved keysx");
    expect(text("\x1b]8;;http://x\x1b\\link\x1b]8;;\x07!")).toBe("link!");
  });
});
