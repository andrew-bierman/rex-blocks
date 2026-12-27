import { describe, expect, test } from "bun:test";
import {
  filterBlocks,
  formatDuration,
  formatTimestamp,
  isFailedBlock,
  resolveAuthToken,
  visibleText,
  watchBlocks,
  type BlocksTransport,
} from "./blocks-state";
import type { BlockEntry, BlocksSnapshot } from "./types";

const SAMPLE_BLOCKS: BlockEntry[] = [
  {
    id: "1",
    ts: 1795500000,
    end: 1795500000.12,
    durMs: 120,
    exit: 0,
    cmd: "git status",
    cwd: "/work/proj",
    host: "h",
    block: "block:01",
    session: "session:01",
    actor: "human",
    snippet: "On branch main",
    snippetTruncated: false,
  },
  {
    id: "2",
    ts: 1795500005,
    end: 1795500009.5,
    durMs: 4500,
    exit: 101,
    cmd: "cargo test",
    cwd: "/work/proj",
    host: "h",
    block: "block:01",
    session: "session:01",
    actor: "agent",
    snippet: "test b ... FAILED",
    snippetTruncated: false,
  },
  {
    id: "3",
    ts: 1795500010,
    end: null,
    durMs: null,
    exit: null,
    cmd: "sleep 100",
    cwd: "/work/other",
    host: "h",
    block: "block:01",
    session: "session:01",
    actor: "human",
    snippet: null,
    snippetTruncated: false,
  },
];

describe("blocks-state", () => {
  test("formatDuration formats ms, seconds, and minutes", () => {
    expect(formatDuration({ ts: 10, end: 10.12, durMs: 120 })).toBe("120ms");
    expect(formatDuration({ ts: 10, end: 14.5, durMs: null })).toBe("4.5s");
    expect(formatDuration({ ts: 10, end: 12, durMs: 2000 })).toBe("2s");
    expect(formatDuration({ ts: 10, end: 135, durMs: 125000 })).toBe("2m5s");
    expect(formatDuration({ ts: 10, end: null, durMs: null })).toBeNull();
    // Rounding must not produce "1000ms", "60s" or "1m60s".
    expect(formatDuration({ ts: 0, end: null, durMs: 999.6 })).toBe("1s");
    expect(formatDuration({ ts: 0, end: null, durMs: 59960 })).toBe("1m0s");
    expect(formatDuration({ ts: 0, end: null, durMs: 119600 })).toBe("2m0s");
  });

  test("formatTimestamp returns non-empty string for valid epoch seconds", () => {
    expect(formatTimestamp(1795500000).length).toBeGreaterThan(0);
    expect(formatTimestamp(0)).toBe("");
  });

  test("isFailedBlock identifies non-zero exits only", () => {
    expect(isFailedBlock({ exit: 0 })).toBe(false);
    expect(isFailedBlock({ exit: null })).toBe(false);
    expect(isFailedBlock({ exit: 1 })).toBe(true);
    expect(isFailedBlock({ exit: 101 })).toBe(true);
  });

  test("filterBlocks returns newest-first and applies filter pills + search query", () => {
    const all = filterBlocks(SAMPLE_BLOCKS, "all", "");
    expect(all.map((b) => b.id)).toEqual(["3", "2", "1"]);

    expect(filterBlocks(SAMPLE_BLOCKS, "failed", "").map((b) => b.id)).toEqual(["2"]);
    expect(filterBlocks(SAMPLE_BLOCKS, "agent", "").map((b) => b.id)).toEqual(["2"]);
    expect(filterBlocks(SAMPLE_BLOCKS, "human", "").map((b) => b.id)).toEqual(["3", "1"]);

    // Search matches cmd, cwd, and snippet
    expect(filterBlocks(SAMPLE_BLOCKS, "all", "cargo").map((b) => b.id)).toEqual(["2"]);
    expect(filterBlocks(SAMPLE_BLOCKS, "all", "/work/other").map((b) => b.id)).toEqual(["3"]);
    expect(filterBlocks(SAMPLE_BLOCKS, "all", "On branch").map((b) => b.id)).toEqual(["1"]);
  });

  test("resolveAuthToken extracts token from search query", () => {
    expect(resolveAuthToken("?token=abc123")).toBe("abc123");
    expect(resolveAuthToken("")).toBeNull();
  });
});

describe("visibleText", () => {
  test("shows what a command would otherwise hide", () => {
    expect(visibleText("echo a\nrm b\tc")).toBe("echo a⏎rm b␉c");
    expect(visibleText("a\u202eb\u200bc\u3164d\u009be")).toBe("a\ufffdb\ufffdc\ufffdd\ufffde");
    expect(visibleText("echo \u{1f468}\u200d\u{1f4bb} \u26a0\ufe0f")).toBe("echo \u{1f468}\u200d\u{1f4bb} \u26a0\ufe0f");
  });
});

describe("watchBlocks", () => {
  const snap = (skipped: number): BlocksSnapshot => ({
    session: "s",
    origin: "b",
    blocks: [],
    skipped,
    olderHistoryNotLoaded: false,
  });

  function start() {
    let answer!: (r: Response) => void;
    let fail!: (e: Error) => void;
    const stream = { onmessage: null, closed: false, close() { this.closed = true; } } as {
      onmessage: ((ev: { data: string }) => void) | null;
      closed: boolean;
      close(): void;
    };
    const transport: BlocksTransport = {
      fetch: () => new Promise((resolve, reject) => { answer = resolve; fail = reject; }),
      openEvents: () => stream,
    };
    const seen: number[] = [];
    const errors: string[] = [];
    const stop = watchBlocks(null, (s) => seen.push(s.skipped), (e) => errors.push(e), transport);
    return { answer, fail, stream, seen, errors, stop };
  }
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

  test("a slow first load does not replace a newer event", async () => {
    const w = start();
    w.stream.onmessage?.({ data: JSON.stringify(snap(2)) });
    w.answer(Response.json(snap(1)));
    await settle();
    expect(w.seen).toEqual([2]);
  });

  test("frames and responses that are JSON but not a snapshot are ignored", async () => {
    const w = start();
    for (const data of ["null", "42", '"x"', "[]", "{}", '{"blocks":null}']) {
      w.stream.onmessage?.({ data });
    }
    expect(w.seen).toEqual([]);
    w.stream.onmessage?.({ data: JSON.stringify(snap(3)) });
    expect(w.seen).toEqual([3]);

    const bad = start();
    bad.answer(Response.json({}));
    await settle();
    expect(bad.seen).toEqual([]);
    expect(bad.errors).toEqual(["Unexpected response from /api/blocks"]);
  });

  test("a failed first load is no error once events arrive", async () => {
    const w = start();
    w.stream.onmessage?.({ data: JSON.stringify(snap(2)) });
    w.fail(new Error("reset"));
    await settle();
    expect(w.errors).toEqual([]);
  });

  test("uses the first load, reports its failure, and stops", async () => {
    const ok = start();
    ok.answer(Response.json(snap(1)));
    await settle();
    expect(ok.seen).toEqual([1]);

    const bad = start();
    bad.answer(new Response("", { status: 401 }));
    await settle();
    expect(bad.errors).toEqual(["Failed to load blocks (401)"]);

    const stopped = start();
    stopped.stop();
    stopped.answer(Response.json(snap(1)));
    stopped.stream.onmessage?.({ data: JSON.stringify(snap(2)) });
    await settle();
    expect(stopped.seen).toEqual([]);
    expect(stopped.stream.closed).toBe(true);
  });
});
