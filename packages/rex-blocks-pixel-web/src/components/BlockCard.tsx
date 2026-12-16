import { useState } from "react";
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
import { formatDuration, formatTimestamp } from "../blocks-state";
import { cn } from "../lib/utils";
import type { BlockEntry } from "../types";

interface BlockCardProps {
  block: BlockEntry;
  expanded: boolean;
  onToggle: () => void;
}

function ExitPill({ exit }: { exit: number | null }) {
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
        "rounded-ui border bg-surface overflow-hidden",
        failed ? "border-danger-border" : "border-hairline",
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
        className="w-full text-left px-2.5 py-2 flex items-start justify-between gap-2 cursor-pointer select-none hover:bg-surface-hover transition-colors"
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
            <code className="font-mono text-[12.5px] font-medium text-foreground truncate min-w-0">
              {block.cmd}
            </code>
          </div>

          <div className="flex flex-wrap items-center gap-1.5 pl-5 text-[10.5px] text-muted">
            <ExitPill exit={block.exit} />

            {dur && (
              <span className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 tabular-nums">
                <ClockIcon className="size-2.5 opacity-75" />
                {dur}
              </span>
            )}

            {block.cwd && (
              <span
                title={block.cwd}
                className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 max-w-[140px] sm:max-w-[240px] truncate font-mono"
              >
                <FolderIcon className="size-2.5 shrink-0 opacity-75" />
                <span className="truncate">{block.cwd}</span>
              </span>
            )}

            {block.actor !== "unknown" && (
              <span className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas px-1.5 py-0.5 capitalize">
                {block.actor === "agent" ? (
                  <BotIcon className="size-2.5 opacity-80" />
                ) : (
                  <UserIcon className="size-2.5 opacity-80" />
                )}
                {block.actor}
              </span>
            )}

            {timeStr && (
              <span className="ml-auto text-[10.5px] font-mono opacity-75 tabular-nums">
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
            title="Copy command"
            onClick={() => void copyText(block.cmd, "cmd")}
            className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas hover:bg-surface-hover px-1.5 py-1 text-[10.5px] font-medium text-foreground transition-colors cursor-pointer"
          >
            {copiedCmd ? (
              <CheckIcon className="size-3 text-success" />
            ) : (
              <CopyIcon className="size-3 text-muted" />
            )}
            <span>Cmd</span>
          </button>

          {hasSnippet && (
            <button
              type="button"
              title="Copy output"
              onClick={() => void copyText(block.snippet ?? "", "out")}
              className="inline-flex items-center gap-1 rounded-[4px] border border-hairline bg-canvas hover:bg-surface-hover px-1.5 py-1 text-[10.5px] font-medium text-foreground transition-colors cursor-pointer"
            >
              {copiedOut ? (
                <CheckIcon className="size-3 text-success" />
              ) : (
                <CopyIcon className="size-3 text-muted" />
              )}
              <span>Out</span>
            </button>
          )}
        </div>
      </div>

      {expanded && (
        <div className="border-t border-hairline bg-output px-2.5 py-2">
          {hasSnippet ? (
            <div className="space-y-1">
              <pre className="font-mono text-[11.5px] leading-relaxed text-foreground/90 whitespace-pre overflow-x-auto max-h-96 overflow-y-auto m-0">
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
}
