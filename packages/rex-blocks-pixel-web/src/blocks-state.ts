import type { BlockEntry, FilterMode } from "./types";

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
