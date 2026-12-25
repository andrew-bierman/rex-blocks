import { describe, expect, test } from "bun:test";
import { filterBlocks, formatDuration, formatTimestamp, isFailedBlock, resolveAuthToken } from "./blocks-state";
import type { BlockEntry } from "./types";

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
