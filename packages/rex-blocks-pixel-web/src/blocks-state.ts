import type { BlockEntry, BlocksSnapshot, FilterMode } from "./types";

export function resolveAuthToken(search: string = typeof window !== "undefined" ? window.location.search : ""): string | null {
  if (!search) return null;
  const params = new URLSearchParams(search);
  const token = params.get("token");
  if (token && typeof window !== "undefined" && window.history?.replaceState) {
    window.history.replaceState(null, "", "/");
  }
  return token;
}

export function formatDuration(entry: Pick<BlockEntry, "ts" | "end" | "durMs">): string | null {
  let ms = entry.durMs;
  if (ms == null && entry.end != null && entry.end >= entry.ts) {
    ms = Math.round((entry.end - entry.ts) * 1000);
  }
  if (ms == null || !Number.isFinite(ms) || ms < 0) return null;
  // Thresholds sit where the rounded text would tip over ("1000ms", "60s", "1m60s").
  if (ms < 999.5) return `${Math.round(ms)}ms`;
  const secs = ms / 1000;
  if (secs < 59.95) return `${secs.toFixed(1).replace(/\.0$/, "")}s`;
  const total = Math.round(secs);
  return `${Math.floor(total / 60)}m${total % 60}s`;
}

export function formatTimestamp(tsSeconds: number): string {
  if (!Number.isFinite(tsSeconds) || tsSeconds <= 0) return "";
  const date = new Date(tsSeconds * 1000);
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function isFailedBlock(entry: Pick<BlockEntry, "exit">): boolean {
  return entry.exit !== null && entry.exit !== 0;
}

export function filterBlocks(
  blocks: BlockEntry[],
  filter: FilterMode,
  query: string,
): BlockEntry[] {
  const q = query.trim().toLowerCase();
  const filtered: BlockEntry[] = [];

  for (let i = blocks.length - 1; i >= 0; i -= 1) {
    const b = blocks[i];
    if (filter === "failed" && !isFailedBlock(b)) continue;
    if (filter === "agent" && b.actor !== "agent") continue;
    if (filter === "human" && b.actor !== "human") continue;

    if (q.length > 0) {
      const cmdMatch = b.cmd.toLowerCase().includes(q);
      const cwdMatch = b.cwd ? b.cwd.toLowerCase().includes(q) : false;
      const snipMatch = b.snippet ? b.snippet.toLowerCase().includes(q) : false;
      if (!cmdMatch && !cwdMatch && !snipMatch) continue;
    }

    filtered.push(b);
  }

  return filtered;
}

// Characters that draw as nothing or reorder text. Same list as `is_invisible` in src/ledger.rs.
const INVISIBLE =
  /[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e0fff}]/gu;

/**
 * One line of text with nothing hidden, as `one_line` in src/ui.rs: HTML would show
 * `echo a\nrm b` as `echo a rm b`, and U+202E would reorder what follows it.
 */
export function visibleText(text: string): string {
  return text
    .replace(/\n/g, "⏎")
    .replace(/[\x00-\x1f]/g, (c) => String.fromCharCode(0x2400 + c.charCodeAt(0)))
    .replace(/[\x7f-\x9f]/g, "\ufffd")
    .replace(INVISIBLE, "\ufffd");
}

export interface BlocksTransport {
  fetch(url: string, init: { headers: Record<string, string> }): Promise<Response>;
  openEvents(url: string): {
    onmessage: ((ev: { data: string }) => void) | null;
    close(): void;
  };
}

const browserTransport: BlocksTransport = {
  fetch: (url, init) => fetch(url, init),
  openEvents: (url) => {
    // Reconnects by itself after an error.
    const source = new EventSource(url);
    const stream: ReturnType<BlocksTransport["openEvents"]> = {
      onmessage: null,
      close: () => source.close(),
    };
    source.onmessage = (ev) => stream.onmessage?.(ev);
    return stream;
  },
};

/** Valid JSON is not enough: `null` or `{}` would reach the list and throw while rendering. */
function isSnapshot(value: unknown): value is BlocksSnapshot {
  return (
    typeof value === "object" && value !== null && Array.isArray((value as BlocksSnapshot).blocks)
  );
}

/** Load the snapshot, then follow the event stream. Returns the function that stops both. */
export function watchBlocks(
  token: string | null,
  onSnapshot: (snapshot: BlocksSnapshot) => void,
  onError: (message: string) => void,
  transport: BlocksTransport = browserTransport,
): () => void {
  const headers: Record<string, string> = { "X-Rex-Panel": "1" };
  if (token) headers["X-Rex-Token"] = token;
  let closed = false;
  // The first load can finish after an event and be older. The stream sends every later change.
  let live = false;

  transport
    .fetch("/api/blocks", { headers })
    .then(async (res) => {
      if (!res.ok) throw new Error(`Failed to load blocks (${res.status})`);
      const data: unknown = await res.json();
      if (!isSnapshot(data)) throw new Error("Unexpected response from /api/blocks");
      return data;
    })
    .then((data) => {
      if (!closed && !live) onSnapshot(data);
    })
    .catch((err) => {
      if (!closed && !live) onError(err instanceof Error ? err.message : String(err));
    });

  const events = transport.openEvents(
    token ? `/api/events?token=${encodeURIComponent(token)}` : "/api/events",
  );
  events.onmessage = (ev) => {
    if (closed) return;
    let next: unknown;
    try {
      next = JSON.parse(ev.data);
    } catch {
      return; // ignore malformed event frames
    }
    if (!isSnapshot(next)) return;
    live = true;
    onSnapshot(next);
  };

  return () => {
    closed = true;
    events.close();
  };
}
