import { useState } from "react";
import {
  BotIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ClockIcon,
  CopyIcon,
  FolderIcon,
  TerminalIcon,
  UserIcon,
} from "lucide-react";
import { formatDuration, formatTimestamp } from "../blocks-state";
import { cn } from "../lib/glass-cn";
import { glassVariants } from "../lib/glass-variants";
import type { BlockEntry } from "../types";

interface BlockCardProps {
  block: BlockEntry;
  expanded: boolean;
  onToggle: () => void;
}

function ExitPill({ exit }: { exit: number | null }) {
  if (exit === null) {
    return (
      <span className="inline-flex items-center gap-1 rounded-full border border-amber-500/35 bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-600 dark:text-amber-300">
        <span className="size-1.5 rounded-full bg-amber-500 animate-pulse" />
        running
      </span>
    );
  }
  if (exit === 0) {
    return (
      <span className="inline-flex items-center rounded-full border border-emerald-500/35 bg-emerald-500/15 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-300 tabular-nums">
        0
      </span>
    );
  }
  return (
    <span className="inline-flex items-center rounded-full border border-red-500/35 bg-red-500/15 px-2 py-0.5 text-[11px] font-medium text-red-700 dark:text-red-300 tabular-nums">
      exit {exit}
    </span>
  );
}

export function BlockCard({ block, expanded, onToggle }: BlockCardProps) {
  const [copiedCmd, setCopiedCmd] = useState(false);
  const [copiedOut, setCopiedOut] = useState(false);

  const dur = formatDuration(block);
  const timeStr = formatTimestamp(block.ts);
  const hasSnippet = Boolean(block.snippet && block.snippet.length > 0);
  const failed = block.exit !== null && block.exit !== 0;

  const copyText = async (text: string, which: "cmd" | "out") => {
    try {
      await navigator.clipboard.writeText(text);
      if (which === "cmd") {
        setCopiedCmd(true);
        setTimeout(() => setCopiedCmd(false), 1400);
      } else {
        setCopiedOut(true);
        setTimeout(() => setCopiedOut(false), 1400);
      }
    } catch {
      // Clipboard may be restricted in headless contexts
    }
  };

  return (
    <article
      className={cn(
        glassVariants({
          variant: "material",
          intensity: "regular",
          tint: failed ? "destructive" : "none",
        }),
        "rounded-surface overflow-hidden transition-all duration-150",
      )}
    >
      <div
        role="button"
        tabIndex={0}
        onClick={onToggle}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onToggle();
          }
        }}
        aria-expanded={expanded}
        className="w-full text-left px-3.5 py-2.5 flex items-start justify-between gap-3 cursor-pointer select-none hover:bg-fill-faint transition-colors"
      >
        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex items-center gap-2">
            <span className="text-muted-foreground shrink-0">
              {expanded ? (
                <ChevronDownIcon className="size-3.5" />
              ) : (
                <ChevronRightIcon className="size-3.5" />
              )}
            </span>
            <TerminalIcon className="size-3.5 text-muted-foreground shrink-0" />
            <code className="font-glass-mono text-[13px] font-medium text-foreground truncate">
              {block.cmd}
            </code>
          </div>

          <div className="flex flex-wrap items-center gap-1.5 pl-5.5 text-[11px] text-muted-foreground">
            <ExitPill exit={block.exit} />

            {dur && (
              <span className="inline-flex items-center gap-1 rounded-full bg-fill px-2 py-0.5 tabular-nums">
                <ClockIcon className="size-3 opacity-75" />
                {dur}
              </span>
            )}

            {block.cwd && (
              <span
                title={block.cwd}
                className="inline-flex items-center gap-1 rounded-full bg-fill px-2 py-0.5 max-w-[240px] truncate font-glass-mono"
              >
                <FolderIcon className="size-3 shrink-0 opacity-75" />
                <span className="truncate">{block.cwd}</span>
              </span>
            )}

            {block.actor !== "unknown" && (
              <span className="inline-flex items-center gap-1 rounded-full bg-fill px-2 py-0.5 capitalize">
                {block.actor === "agent" ? (
                  <BotIcon className="size-3 opacity-80" />
                ) : (
                  <UserIcon className="size-3 opacity-80" />
                )}
                {block.actor}
              </span>
            )}

            {timeStr && (
              <span className="ml-auto text-[11px] opacity-75 tabular-nums">
                {timeStr}
              </span>
            )}
          </div>
        </div>

        <div
          className="flex items-center gap-1 shrink-0 pt-0.5"
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            title="Copy command"
            onClick={() => void copyText(block.cmd, "cmd")}
            className="inline-flex items-center gap-1 rounded-control-xs bg-fill hover:bg-fill-strong px-2 py-1 text-[11px] font-medium text-foreground transition-colors cursor-pointer"
          >
            {copiedCmd ? (
              <CheckIcon className="size-3 text-emerald-500" />
            ) : (
              <CopyIcon className="size-3 opacity-75" />
            )}
            <span>Cmd</span>
          </button>

          {hasSnippet && (
            <button
              type="button"
              title="Copy output"
              onClick={() => void copyText(block.snippet ?? "", "out")}
              className="inline-flex items-center gap-1 rounded-control-xs bg-fill hover:bg-fill-strong px-2 py-1 text-[11px] font-medium text-foreground transition-colors cursor-pointer"
            >
              {copiedOut ? (
                <CheckIcon className="size-3 text-emerald-500" />
              ) : (
                <CopyIcon className="size-3 opacity-75" />
              )}
              <span>Out</span>
            </button>
          )}
        </div>
      </div>

      {expanded && (
        <div className="border-t border-separator bg-fill-faint px-3.5 py-2.5">
          {hasSnippet ? (
            <div className="space-y-1">
              <pre className="font-glass-mono text-[12px] leading-relaxed text-foreground/90 whitespace-pre-wrap break-words max-h-96 overflow-y-auto">
                {block.snippet}
              </pre>
              {block.snippetTruncated && (
                <p className="text-[11px] text-muted-foreground italic">
                  Output truncated at 16 KiB
                </p>
              )}
            </div>
          ) : (
            <p className="text-[12px] text-muted-foreground italic">
              No output snippet recorded for this command.
            </p>
          )}
        </div>
      )}
    </article>
  );
}
