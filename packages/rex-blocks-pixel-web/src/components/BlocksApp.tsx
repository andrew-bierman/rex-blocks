import { useEffect, useMemo, useState } from "react";
import {
  ChevronsDownUpIcon,
  ChevronsUpDownIcon,
  PaletteIcon,
  SearchIcon,
  TerminalSquareIcon,
  XIcon,
} from "lucide-react";
import { filterBlocks, resolveAuthToken } from "../blocks-state";
import {
  applyTheme,
  parseThemeParams,
  THEME_PRESET_LIST,
  type ThemePresetId,
} from "../lib/theme";
import { cn } from "../lib/utils";
import type { BlocksSnapshot, FilterMode } from "../types";
import { BlockCard } from "./BlockCard";

function useBlocksTheme() {
  const [initialParams] = useState(() => parseThemeParams());
  const [preset, setPreset] = useState<ThemePresetId>(
    initialParams.themePreset ?? "auto",
  );

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const sync = () => {
      applyTheme(preset, initialParams.terminalTheme, {
        systemDark: media.matches,
      });
    };

    sync();
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, [preset, initialParams.terminalTheme]);

  return {
    preset,
    setPreset,
    hasTerminalTheme: initialParams.terminalTheme !== null,
  };
}

const FILTER_OPTIONS: { id: FilterMode; label: string }[] = [
  { id: "all", label: "All" },
  { id: "failed", label: "Failed" },
  { id: "agent", label: "Agent" },
  { id: "human", label: "Human" },
];

export function BlocksApp() {
  const { preset: themePreset, setPreset: setThemePreset, hasTerminalTheme } = useBlocksTheme();
  const [snapshot, setSnapshot] = useState<BlocksSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<FilterMode>("all");
  const [query, setQuery] = useState("");
  const [defaultExpanded, setDefaultExpanded] = useState(false);
  const [overrides, setOverrides] = useState<Record<string, boolean>>({});

  useEffect(() => {
    const token = resolveAuthToken();
    const headers: Record<string, string> = { "X-Rex-Panel": "1" };
    if (token) headers["X-Rex-Token"] = token;

    let closed = false;

    fetch("/api/blocks", { headers })
      .then(async (res) => {
        if (!res.ok) throw new Error(`Failed to load blocks (${res.status})`);
        return (await res.json()) as BlocksSnapshot;
      })
      .then((data) => {
        if (!closed) {
          setSnapshot(data);
          setError(null);
        }
      })
      .catch((err) => {
        if (!closed) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });

    const sseUrl = token ? `/api/events?token=${encodeURIComponent(token)}` : "/api/events";
    const es = new EventSource(sseUrl);
    es.onmessage = (ev) => {
      try {
        const next = JSON.parse(ev.data) as BlocksSnapshot;
        if (!closed) {
          setSnapshot(next);
          setError(null);
        }
      } catch {
        // ignore malformed event frames
      }
    };
    es.onerror = () => {
      // EventSource automatically reconnects
    };

    return () => {
      closed = true;
      es.close();
    };
  }, []);

  const visibleBlocks = useMemo(() => {
    if (!snapshot) return [];
    return filterBlocks(snapshot.blocks, filter, query);
  }, [snapshot, filter, query]);

  const toggleAll = () => {
    setDefaultExpanded((prev) => !prev);
    setOverrides({});
  };

  const toggleOne = (id: string) => {
    setOverrides((prev) => {
      const current = prev[id] ?? defaultExpanded;
      return { ...prev, [id]: !current };
    });
  };

  return (
    <div className="min-h-screen flex flex-col bg-canvas text-foreground">
      <header className="sticky top-0 z-20 bg-canvas border-b border-hairline px-2.5 py-2 sm:px-3.5 flex flex-col gap-2">
        <div className="flex items-center justify-between gap-2 min-w-0">
          <div className="flex items-center gap-1.5 min-w-0">
            <TerminalSquareIcon className="size-4 text-accent shrink-0" />
            <h1 className="text-[13px] font-semibold tracking-tight truncate">
              Rex Blocks
            </h1>
            {snapshot?.origin && (
              <span className="hidden sm:inline-flex items-center rounded-[4px] border border-hairline bg-surface px-1.5 py-0.5 font-mono text-[10.5px] text-muted truncate max-w-[180px]">
                {snapshot.origin}
              </span>
            )}
            <span className="inline-flex items-center rounded-[4px] border border-hairline bg-surface px-1.5 py-0.5 font-mono text-[10.5px] text-muted tabular-nums shrink-0">
              {visibleBlocks.length}
              {snapshot ? `/${snapshot.blocks.length}` : ""}
            </span>
          </div>

          <div className="flex items-center gap-1 shrink-0">
            <button
              type="button"
              onClick={toggleAll}
              title={defaultExpanded ? "Collapse all" : "Expand all"}
              className="inline-flex items-center gap-1 rounded-ui border border-hairline bg-surface hover:bg-surface-hover px-2 py-1 text-[11px] font-medium text-foreground transition-colors cursor-pointer whitespace-nowrap"
            >
              {defaultExpanded ? (
                <>
                  <ChevronsDownUpIcon className="size-3.5" />
                  <span className="hidden xs:inline sm:inline">Collapse All</span>
                </>
              ) : (
                <>
                  <ChevronsUpDownIcon className="size-3.5" />
                  <span className="hidden xs:inline sm:inline">Expand All</span>
                </>
              )}
            </button>

            <label className="inline-flex items-center gap-1 rounded-ui border border-hairline bg-surface hover:bg-surface-hover px-1.5 py-1 text-[11px] font-medium text-foreground transition-colors">
              <PaletteIcon className="size-3.5 text-muted shrink-0" />
              <select
                aria-label="Theme"
                value={themePreset}
                onChange={(e) => setThemePreset(e.target.value as ThemePresetId)}
                className="bg-transparent text-[11px] font-medium text-foreground outline-none cursor-pointer pr-0.5"
              >
                {THEME_PRESET_LIST.map((p) => (
                  <option key={p.id} value={p.id} className="bg-surface text-foreground">
                    {p.id === "auto" && hasTerminalTheme ? "Auto (Terminal)" : p.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <div className="relative flex-1 min-w-[160px]">
            <SearchIcon className="size-3.5 text-muted absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter commands, cwd, output..."
              className="w-full rounded-ui border border-hairline bg-surface pl-7 pr-7 py-1 text-[12px] text-foreground placeholder:text-muted outline-none focus:border-accent"
            />
            {query && (
              <button
                type="button"
                onClick={() => setQuery("")}
                aria-label="Clear search"
                className="absolute right-2 top-1/2 -translate-y-1/2 text-muted hover:text-foreground cursor-pointer"
              >
                <XIcon className="size-3.5" />
              </button>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1">
            {FILTER_OPTIONS.map((opt) => {
              const active = filter === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setFilter(opt.id)}
                  className={cn(
                    "rounded-ui border px-2 py-1 text-[11px] font-medium transition-colors cursor-pointer",
                    active
                      ? "border-accent bg-accent text-accent-fg"
                      : "border-hairline bg-surface hover:bg-surface-hover text-foreground",
                  )}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      </header>

      <div className="flex-1 flex flex-col gap-2 px-2.5 py-2.5 sm:px-3.5 sm:py-3">
        {error && (
          <div className="rounded-ui border border-danger-border bg-danger-bg px-3 py-2 text-[12px] text-danger">
            {error}
          </div>
        )}

        {snapshot && (snapshot.skipped > 0 || snapshot.olderHistoryNotLoaded) && (
          <div className="flex flex-wrap items-center gap-2 px-0.5 text-[11px] text-muted">
            {snapshot.skipped > 0 && <span>{snapshot.skipped} lines skipped</span>}
            {snapshot.olderHistoryNotLoaded && (
              <span>(older history not loaded)</span>
            )}
          </div>
        )}

        <main className="flex-1 flex flex-col gap-1.5 pb-4">
          {snapshot && visibleBlocks.length === 0 ? (
            <div className="rounded-ui border border-hairline bg-surface p-6 text-center text-[12.5px] text-muted">
              {snapshot.blocks.length === 0
                ? "No recorded commands for this pane yet."
                : "No commands match the current filter."}
            </div>
          ) : (
            visibleBlocks.map((block) => (
              <BlockCard
                key={block.id}
                block={block}
                expanded={overrides[block.id] ?? defaultExpanded}
                onToggle={() => toggleOne(block.id)}
              />
            ))
          )}
        </main>
      </div>
    </div>
  );
}
