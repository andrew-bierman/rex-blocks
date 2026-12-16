import { useEffect, useMemo, useState } from "react";
import {
  ChevronsDownUpIcon,
  ChevronsUpDownIcon,
  MonitorIcon,
  MoonIcon,
  SearchIcon,
  SunIcon,
  TerminalSquareIcon,
  XIcon,
} from "lucide-react";
import { filterBlocks, resolveAuthToken } from "../blocks-state";
import { cn } from "../lib/glass-cn";
import { glassVariants } from "../lib/glass-variants";
import type { BlocksSnapshot, FilterMode } from "../types";
import { BlockCard } from "./BlockCard";

type ThemeMode = "system" | "light" | "dark";

function useThemeMode() {
  const [mode, setMode] = useState<ThemeMode>("system");

  useEffect(() => {
    const root = document.documentElement;
    const media = window.matchMedia("(prefers-color-scheme: dark)");

    const apply = () => {
      const isDark = mode === "dark" || (mode === "system" && media.matches);
      root.classList.toggle("dark", isDark);
    };

    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [mode]);

  const cycle = () => {
    setMode((prev) =>
      prev === "system" ? "light" : prev === "light" ? "dark" : "system",
    );
  };

  return { mode, cycle };
}

const FILTER_OPTIONS: { id: FilterMode; label: string }[] = [
  { id: "all", label: "All" },
  { id: "failed", label: "Failed" },
  { id: "agent", label: "Agent" },
  { id: "human", label: "Human" },
];

export function BlocksApp() {
  const { mode: themeMode, cycle: cycleTheme } = useThemeMode();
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

  const ThemeIcon =
    themeMode === "dark" ? MoonIcon : themeMode === "light" ? SunIcon : MonitorIcon;

  return (
    <div className="min-h-screen flex flex-col p-3 sm:p-4 gap-3 text-foreground">
      <header
        className={cn(
          glassVariants({ variant: "liquid", elevation: "raised" }),
          "sticky top-3 z-20 rounded-surface px-3.5 py-2.5 flex flex-col gap-2.5",
        )}
      >
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <TerminalSquareIcon className="size-4 text-primary shrink-0" />
            <h1 className="type-headline text-[14px] font-semibold truncate">
              Rex Blocks
            </h1>
            {snapshot?.origin && (
              <span className="hidden sm:inline-flex items-center rounded-full bg-fill px-2 py-0.5 font-glass-mono text-[11px] text-muted-foreground truncate max-w-[180px]">
                {snapshot.origin}
              </span>
            )}
            <span className="inline-flex items-center rounded-full bg-fill px-2 py-0.5 text-[11px] text-muted-foreground tabular-nums">
              {visibleBlocks.length}
              {snapshot ? ` / ${snapshot.blocks.length}` : ""}
            </span>
          </div>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={toggleAll}
              title={defaultExpanded ? "Collapse all" : "Expand all"}
              className="inline-flex items-center gap-1 rounded-control-xs bg-fill hover:bg-fill-strong px-2.5 py-1 text-[11px] font-medium transition-colors cursor-pointer"
            >
              {defaultExpanded ? (
                <>
                  <ChevronsDownUpIcon className="size-3.5" />
                  <span>Collapse All</span>
                </>
              ) : (
                <>
                  <ChevronsUpDownIcon className="size-3.5" />
                  <span>Expand All</span>
                </>
              )}
            </button>

            <button
              type="button"
              onClick={cycleTheme}
              title={`Theme: ${themeMode}`}
              className="inline-flex items-center justify-center rounded-control-xs bg-fill hover:bg-fill-strong p-1.5 transition-colors cursor-pointer"
            >
              <ThemeIcon className="size-3.5" />
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[200px]">
            <SearchIcon className="size-3.5 text-muted-foreground absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search command, cwd, or output..."
              className="w-full rounded-control-sm bg-fill pl-8 pr-7 py-1.5 text-[12.5px] text-foreground placeholder:text-muted-foreground outline-none focus:ring-2 focus:ring-ring"
            />
            {query && (
              <button
                type="button"
                onClick={() => setQuery("")}
                aria-label="Clear search"
                className="absolute right-2 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground cursor-pointer"
              >
                <XIcon className="size-3.5" />
              </button>
            )}
          </div>

          <div className="flex items-center gap-1">
            {FILTER_OPTIONS.map((opt) => {
              const active = filter === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setFilter(opt.id)}
                  className={cn(
                    "rounded-full px-2.5 py-1 text-[11.5px] font-medium transition-colors cursor-pointer",
                    active
                      ? "bg-primary text-primary-foreground shadow-sm"
                      : "bg-fill hover:bg-fill-strong text-foreground/85",
                  )}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>
      </header>

      {error && (
        <div
          className={cn(
            glassVariants({ variant: "material", tint: "destructive" }),
            "rounded-surface px-3.5 py-2.5 text-[12.5px] text-destructive-ink",
          )}
        >
          {error}
        </div>
      )}

      {snapshot && (snapshot.skipped > 0 || snapshot.olderHistoryNotLoaded) && (
        <div className="flex flex-wrap items-center gap-2 px-1 text-[11px] text-muted-foreground">
          {snapshot.skipped > 0 && <span>{snapshot.skipped} lines skipped</span>}
          {snapshot.olderHistoryNotLoaded && (
            <span>(older history not loaded)</span>
          )}
        </div>
      )}

      <main className="flex-1 flex flex-col gap-2 pb-6">
        {snapshot && visibleBlocks.length === 0 ? (
          <div
            className={cn(
              glassVariants({ variant: "material", intensity: "subtle" }),
              "rounded-surface p-8 text-center text-[13px] text-muted-foreground",
            )}
          >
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
  );
}
