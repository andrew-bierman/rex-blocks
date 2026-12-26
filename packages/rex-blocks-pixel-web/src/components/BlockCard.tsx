import { memo, useState } from "react";
import {
  BotIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ClockIcon,
  CopyIcon,
  FolderIcon,
  UserIcon,
} from "lucide-react";
import { formatDuration, formatTimestamp, visibleText } from "../blocks-state";
import { cn } from "../lib/utils";
import type { BlockEntry } from "../types";

interface BlockCardProps {
  block: BlockEntry;
  expanded: boolean;
  onToggle: (id: string) => void;
}

function ExitPill({ exit, ended }: { exit: number | null; ended: boolean }) {
  if (exit === null && ended) {
    return (
      <span
        title="Finished; the ledger recorded no exit code"
        className="inline-flex items-center rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 text-[10.5px] font-mono font-medium text-muted"
      >
        ?
      </span>
    );
  }
  if (exit === null) {
    return (
      <span className="inline-flex items-center gap-1 rounded-[4px] border border-warning-border bg-warning-bg px-1.5 py-0.5 text-[10.5px] font-mono font-medium text-warning">
        <span className="size-1.5 rounded-full bg-warning animate-pulse" />
        run
      </span>
    );
  }
  if (exit === 0) {
    return (
      <span className="inline-flex items-center rounded-[4px] border border-success-border bg-success-bg px-1.5 py-0.5 text-[10.5px] font-mono font-medium text-success tabular-nums">
        0
      </span>
    );
  }
  return (
    <span className="inline-flex items-center rounded-[4px] border border-danger-border bg-danger-bg px-1.5 py-0.5 text-[10.5px] font-mono font-medium text-danger tabular-nums">
      exit {exit}
    </span>
  );
}

// Every snapshot carries new objects, so compare what the card shows.
function sameCard(a: BlockCardProps, b: BlockCardProps): boolean {
  if (a.expanded !== b.expanded || a.onToggle !== b.onToggle) return false;
  const keys = Object.keys({ ...a.block, ...b.block }) as (keyof BlockEntry)[];
  return keys.every((k) => a.block[k] === b.block[k]);
}

export const BlockCard = memo(function BlockCard({ block, expanded, onToggle }: BlockCardProps) {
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
        "rounded-ui border bg-surface overflow-hidden",
        failed ? "border-danger-border" : "border-hairline",
      )}
    >
      <div
        role="button"
        tabIndex={0}
        onClick={() => onToggle(block.id)}
        onKeyDown={(e) => {
          // Enter or Space on a Copy button inside belongs to that button.
          if (e.target !== e.currentTarget) return;
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onToggle(block.id);
          }
        }}
        aria-expanded={expanded}
        className="w-full text-left p-2 @[420px]:px-2.5 @[420px]:py-2 flex items-start justify-between gap-1.5 @[420px]:gap-2 cursor-pointer select-none hover:bg-surface-hover transition-colors min-w-0"
      >
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex items-center gap-1.5 min-w-0">
            <span className="text-muted shrink-0">
              {expanded ? (
                <ChevronDownIcon className="size-3.5" />
              ) : (
                <ChevronRightIcon className="size-3.5" />
              )}
            </span>
            <code className="font-mono text-[12px] @[420px]:text-[12.5px] font-medium text-foreground truncate min-w-0">
              {visibleText(block.cmd)}
            </code>
          </div>

          <div className="flex flex-wrap items-center gap-1 @[420px]:gap-1.5 pl-0 @[420px]:pl-5 text-[10.5px] text-muted min-w-0">
            <ExitPill exit={block.exit} ended={block.end !== null} />

            {dur && (
              <span className="hidden @[260px]:inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 tabular-nums">
                <ClockIcon className="size-2.5 opacity-75" />
                {dur}
              </span>
            )}

            {block.cwd && (
              <span
                title={visibleText(block.cwd)}
                className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 min-w-0 max-w-full @[420px]:max-w-[240px] truncate font-mono"
              >
                <FolderIcon className="size-2.5 shrink-0 opacity-75" />
                <span className="min-w-0 truncate">{visibleText(block.cwd)}</span>
              </span>
            )}

            {block.actor !== "unknown" && (
              <span className="hidden @[260px]:inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 capitalize">
                {block.actor === "agent" ? (
                  <BotIcon className="size-2.5 opacity-80" />
                ) : (
                  <UserIcon className="size-2.5 opacity-80" />
                )}
                {block.actor}
              </span>
            )}

            {timeStr && (
              <span className="hidden @[260px]:inline ml-auto text-[10.5px] font-mono opacity-75 tabular-nums">
                {timeStr}
              </span>
            )}
          </div>
        </div>

        <div
          className="flex items-center gap-1 shrink-0"
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            title={block.cmdTruncated ? "Copy command (cut short by the ledger: incomplete)" : "Copy command"}
            aria-label={block.cmdTruncated ? "Copy incomplete command" : "Copy command"}
            onClick={() => void copyText(block.cmd, "cmd")}
            className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas hover:bg-surface-hover px-1.5 py-1 text-[10.5px] font-medium text-foreground transition-colors cursor-pointer"
          >
            {copiedCmd ? (
              <CheckIcon className="size-3 text-success" />
            ) : (
              <CopyIcon className="size-3 text-muted" />
            )}
            <span className="hidden @[420px]:inline">{block.cmdTruncated ? "Cmd (cut)" : "Cmd"}</span>
          </button>

          {hasSnippet && (
            <button
              type="button"
              title="Copy output"
              aria-label="Copy output"
              onClick={() => void copyText(block.snippet ?? "", "out")}
              className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas hover:bg-surface-hover px-1.5 py-1 text-[10.5px] font-medium text-foreground transition-colors cursor-pointer"
            >
              {copiedOut ? (
                <CheckIcon className="size-3 text-success" />
              ) : (
                <CopyIcon className="size-3 text-muted" />
              )}
              <span className="hidden @[420px]:inline">Out</span>
            </button>
          )}
        </div>
      </div>

      {expanded && (
        <div className="w-full overflow-x-auto border-t border-hairline bg-output p-2 @[420px]:px-2.5 @[420px]:py-2">
          {hasSnippet ? (
            <div className="space-y-1 min-w-0">
              <pre className="w-full font-mono text-[11px] @[420px]:text-[11.5px] leading-relaxed text-foreground/90 whitespace-pre overflow-x-auto max-h-96 overflow-y-auto m-0">
                {block.snippet}
              </pre>
              {block.snippetTruncated && (
                <p className="text-[10.5px] text-muted italic">
                  Output truncated at 16 KiB
                </p>
              )}
            </div>
          ) : (
            <p className="text-[11.5px] text-muted italic">
              No output snippet recorded for this command.
            </p>
          )}
        </div>
      )}
    </article>
  );
}, sameCard);
