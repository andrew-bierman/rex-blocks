import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export type ActorKind = "human" | "agent" | "unknown";

export interface BlockEntry {
  id: string;
  ts: number;
  end: number | null;
  durMs: number | null;
  exit: number | null;
  cmd: string;
  cwd: string | null;
  host: string | null;
  block: string;
  session: string | null;
  actor: ActorKind;
  snippet: string | null;
  snippetTruncated: boolean;
  /** The hook cut the command (`trunc: true`): `cmd` is not the whole command. */
  cmdTruncated: boolean;
}

export interface LedgerSnapshot {
  session: string;
  origin: string;
  blocks: BlockEntry[];
  skipped: number;
  olderHistoryNotLoaded: boolean;
  /** Ledger files that exist but could not be read. */
  unreadable: number;
}

const MAX_LINE_BYTES = 256 * 1024;
const MAX_SNIPPET_BYTES = 16 * 1024;
const MAX_TOTAL_BYTES = 8 * 1024 * 1024;
const MAX_DAY_FILES = 3;
const MAX_ENTRIES = 20_000;

export function defaultLedgerDir(): string {
  const envDir = process.env.REX_LEDGER_DIR;
  if (envDir && envDir.trim().length > 0) {
    return envDir;
  }
  const dataHome = process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share");
  return path.join(dataHome, "rex-ledger");
}

// Characters that draw as nothing or reorder text. Same list as `is_invisible` in src/ledger.rs.
const INVISIBLE =
  /[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e0fff}]/gu;

export function stripAnsiAndControl(input: string): { text: string; truncated: boolean } {
  // Strip string sequences (OSC, DCS, SOS, PM, APC), then CSI, then the remaining
  // ESC sequences, such as the `ESC ( B` that `tput sgr0` prints
  const noAnsi = input
    .replace(/\x1b[\]PX^_][\s\S]*?(?:\x07|\x1b\\|$)/g, "")
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[ -/]*[0-~]/g, "");

  let clean = "";
  for (let i = 0; i < noAnsi.length; i += 1) {
    const code = noAnsi.charCodeAt(i);
    if (code === 0x09 || code === 0x0a || (code >= 0x20 && !(code >= 0x7f && code <= 0x9f))) {
      clean += noAnsi[i];
    }
  }

  clean = clean.replace(INVISIBLE, "\ufffd");

  const buf = Buffer.from(clean, "utf8");
  if (buf.byteLength <= MAX_SNIPPET_BYTES) {
    return { text: clean, truncated: false };
  }

  let end = MAX_SNIPPET_BYTES;
  // Back up if we landed in the middle of a multi-byte UTF-8 sequence
  while (end > 0 && (buf[end] & 0xc0) === 0x80) {
    end -= 1;
  }
  return { text: buf.subarray(0, end).toString("utf8"), truncated: true };
}

type LineParseResult =
  | { status: "entry"; entry: BlockEntry; recoveredSkipped: number }
  | { status: "junk" }
  | { status: "skip" };

function parseObject(obj: Record<string, unknown>): LineParseResult {
  if (obj.v !== undefined && obj.v !== 1) {
    return { status: "skip" };
  }
  if (obj.kind !== undefined && obj.kind !== "command") {
    return { status: "skip" };
  }

  if (typeof obj.ts !== "number" || !Number.isFinite(obj.ts)) {
    return { status: "skip" };
  }
  const ts = obj.ts >= 1e11 ? obj.ts / 1000 : obj.ts;

  if (typeof obj.cmd !== "string") {
    return { status: "skip" };
  }
  const cmd = obj.cmd;

  const block =
    typeof obj.rex_block === "string" && obj.rex_block.length > 0
      ? obj.rex_block
      : typeof obj.block === "string" && obj.block.length > 0
        ? obj.block
        : null;
  if (!block) {
    return { status: "skip" };
  }
  // Same rule as `is_junk` in src/ledger.rs.
  const bare = cmd.trim();
  if (bare.length === 0 || bare.startsWith("PROMPT_COMMAND=") || bare.startsWith("__rl_")) {
    return { status: "junk" };
  }

  const session =
    typeof obj.rex_session === "string" && obj.rex_session.length > 0
      ? obj.rex_session
      : typeof obj.session === "string" && obj.session.length > 0
        ? obj.session
        : null;

  let end: number | null = null;
  if (typeof obj.end === "number" && Number.isFinite(obj.end)) {
    const normalizedEnd = obj.end >= 1e11 ? obj.end / 1000 : obj.end;
    if (normalizedEnd >= ts) {
      end = normalizedEnd;
    }
  }

  let durMs: number | null = null;
  if (typeof obj.dur_ms === "number" && Number.isFinite(obj.dur_ms) && obj.dur_ms >= 0) {
    durMs = obj.dur_ms;
    if (end === null) {
      end = ts + durMs / 1000;
    }
  } else if (end !== null) {
    durMs = Math.round((end - ts) * 1000);
  }

  const exit =
    typeof obj.exit === "number" && Number.isInteger(obj.exit) ? obj.exit : null;
  const cwd = typeof obj.cwd === "string" ? obj.cwd : null;
  const host = typeof obj.host === "string" ? obj.host : null;

  const actor: ActorKind =
    obj.actor === "human" || obj.actor === "agent" ? obj.actor : "unknown";

  const id =
    typeof obj.id === "string" && obj.id.length > 0
      ? obj.id
      : `${block}@${ts.toFixed(6)}`;

  let snippet: string | null = null;
  let snippetTruncated = obj.snippet_truncated === true;
  if (typeof obj.snippet === "string") {
    const cleaned = stripAnsiAndControl(obj.snippet);
    snippet = cleaned.text;
    if (cleaned.truncated) {
      snippetTruncated = true;
    }
  }

  return {
    status: "entry",
    recoveredSkipped: 0,
    entry: {
      id,
      ts,
      end,
      durMs,
      exit,
      cmd,
      cwd,
      host,
      block,
      session,
      actor,
      snippet,
      snippetTruncated,
      cmdTruncated: obj.trunc === true,
    },
  };
}

export function parseLedgerLine(rawLine: string): LineParseResult {
  if (Buffer.byteLength(rawLine, "utf8") > MAX_LINE_BYTES) {
    return { status: "skip" };
  }
  const trimmed = rawLine.trim();
  if (trimmed.length === 0) {
    return { status: "junk" };
  }

  try {
    const parsed = JSON.parse(trimmed) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return { status: "skip" };
    }
    return parseObject(parsed as Record<string, unknown>);
  } catch {
    // Recover from an unterminated fragment followed by an embedded `{"`
    let searchFrom = 1;
    while (searchFrom < trimmed.length) {
      const idx = trimmed.indexOf('{"', searchFrom);
      if (idx < 0) break;
      try {
        const parsed = JSON.parse(trimmed.slice(idx)) as unknown;
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          const res = parseObject(parsed as Record<string, unknown>);
          if (res.status === "entry") {
            return { status: "entry", entry: res.entry, recoveredSkipped: 1 };
          }
          if (res.status === "junk") {
            return { status: "skip" };
          }
        }
      } catch {
        // continue searching
      }
      searchFrom = idx + 2;
    }
    return { status: "skip" };
  }
}

export interface LedgerFilesResolution {
  mode: "file" | "dir";
  watchDir: string;
  files: string[];
  olderHistoryNotLoaded: boolean;
}

export function resolveLedgerFiles(ledgerPath: string): LedgerFilesResolution {
  const resolved = path.resolve(ledgerPath);
  const looksLikeFile =
    resolved.endsWith(".jsonl") ||
    (fs.existsSync(resolved) && fs.statSync(resolved).isFile());

  if (looksLikeFile) {
    return {
      mode: "file",
      watchDir: path.dirname(resolved),
      files: fs.existsSync(resolved) ? [resolved] : [],
      olderHistoryNotLoaded: false,
    };
  }

  const commandsDir = path.join(resolved, "commands");
  const targetDir =
    fs.existsSync(commandsDir) && fs.statSync(commandsDir).isDirectory()
      ? commandsDir
      : resolved;

  if (!fs.existsSync(targetDir) || !fs.statSync(targetDir).isDirectory()) {
    return {
      mode: "dir",
      watchDir: resolved,
      files: [],
      olderHistoryNotLoaded: false,
    };
  }

  const allJsonl = fs
    .readdirSync(targetDir)
    .filter((name) => name.endsWith(".jsonl"))
    .sort()
    .map((name) => path.join(targetDir, name))
    // A directory named `x.jsonl` would make every read throw EISDIR.
    .filter((file) => fs.statSync(file, { throwIfNoEntry: false })?.isFile() === true);

  const older = allJsonl.length > MAX_DAY_FILES;
  const files = older ? allJsonl.slice(allJsonl.length - MAX_DAY_FILES) : allJsonl;

  return {
    mode: "dir",
    watchDir: targetDir,
    files,
    olderHistoryNotLoaded: older,
  };
}

/** Changes whenever a file that `readLedgerSnapshot` would read has changed. */
export function ledgerFingerprint(ledgerPath: string): string {
  const { files, olderHistoryNotLoaded } = resolveLedgerFiles(ledgerPath);
  const stats = files.map((file) => {
    const s = fs.statSync(file, { throwIfNoEntry: false });
    // ctime as well: a file that becomes readable again changes nothing else.
    return s ? `${file}:${s.ino}:${s.size}:${s.mtimeMs}:${s.ctimeMs}` : `${file}:gone`;
  });
  return [olderHistoryNotLoaded, ...stats].join("|");
}

function readTailText(filePath: string, maxBytes: number): { text: string; truncated: boolean } {
  const stat = fs.statSync(filePath);
  if (stat.size <= maxBytes) {
    return { text: fs.readFileSync(filePath, "utf8"), truncated: false };
  }

  const fd = fs.openSync(filePath, "r");
  try {
    // One byte early, so a cut exactly between two lines keeps the second.
    const startOffset = stat.size - maxBytes - 1;
    const buf = Buffer.allocUnsafe(maxBytes + 1);
    const bytesRead = fs.readSync(fd, buf, 0, maxBytes + 1, startOffset);
    const slice = buf.subarray(0, bytesRead);
    const firstNewline = slice.indexOf(0x0a);
    const text =
      firstNewline >= 0
        ? slice.subarray(firstNewline + 1).toString("utf8")
        : slice.toString("utf8");
    return { text, truncated: true };
  } finally {
    fs.closeSync(fd);
  }
}

export function readLedgerSnapshot(
  ledgerPath: string,
  session: string,
  origin: string,
): LedgerSnapshot {
  const resolution = resolveLedgerFiles(ledgerPath);
  let olderHistoryNotLoaded = resolution.olderHistoryNotLoaded;

  // Select newest files within MAX_TOTAL_BYTES budget
  let remainingBytes = MAX_TOTAL_BYTES;
  const chunks: { file: string; text: string }[] = [];
  let unreadable = 0;

  for (let i = resolution.files.length - 1; i >= 0; i -= 1) {
    const file = resolution.files[i];
    try {
      const size = fs.statSync(file).size;
      if (remainingBytes <= 0) {
        if (size > 0) olderHistoryNotLoaded = true;
        continue;
      }
      const { text, truncated } = readTailText(file, remainingBytes);
      if (truncated) olderHistoryNotLoaded = true;
      remainingBytes -= Math.min(size, remainingBytes);
      chunks.unshift({ file, text });
    } catch (err) {
      // One bad file must not hide the others; a deleted one is simply gone.
      if ((err as NodeJS.ErrnoException).code !== "ENOENT") unreadable += 1;
    }
  }

  let skipped = 0;
  const byId = new Map<string, BlockEntry>();

  for (const chunk of chunks) {
    const lastNl = chunk.text.lastIndexOf("\n");
    if (lastNl < 0) {
      // Partial trailing line only; wait until newline arrives
      continue;
    }
    const completeText = chunk.text.slice(0, lastNl);
    const lines = completeText.split("\n");
    for (const line of lines) {
      const res = parseLedgerLine(line);
      if (res.status === "skip") {
        skipped += 1;
        continue;
      }
      if (res.status === "junk") {
        continue;
      }
      skipped += res.recoveredSkipped;
      const entry = res.entry;
      if (entry.block !== origin) continue;
      if (entry.session !== null && entry.session !== session) continue;
      byId.set(entry.id, entry);
    }
  }

  let blocks = Array.from(byId.values());
  // The hook writes a row when its command ends, so a nested `bash` comes after everything
  // run inside it. It names a file by each shell's local date, so files overlap too.
  blocks.sort((a, b) => a.ts - b.ts);
  if (blocks.length > MAX_ENTRIES) {
    olderHistoryNotLoaded = true;
    blocks = blocks.slice(blocks.length - MAX_ENTRIES);
  }

  return {
    session,
    origin,
    blocks,
    skipped,
    olderHistoryNotLoaded,
    unreadable,
  };
}

export class LedgerWatcher {
  private watcher: fs.FSWatcher | null = null;
  private watchTarget: string | null = null;
  private watchIno: number | bigint | null = null;
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private debounceTimer: ReturnType<typeof setTimeout> | null = null;
  private closed = false;
  /** A `rename` event arrived: the watched file or directory may no longer be the one at the path. */
  private renamed = false;

  constructor(
    private readonly ledgerPath: string,
    private readonly onChange: () => void,
    pollMs: number = 500,
  ) {
    this.startWatch();
    this.pollTimer = setInterval(() => {
      if (this.closed) return;
      // A failed or lost watch (inotify limit, directory removed, or replaced between ticks) is retried here.
      if (!this.watcher || this.isWatchStale()) {
        this.stopWatch();
        this.startWatch();
      }
      this.onChange();
    }, pollMs);
  }

  private isWatchStale(): boolean {
    if (!this.watchTarget) return true;
    try {
      const stat = fs.statSync(this.watchTarget);
      return this.watchIno !== null && stat.ino !== this.watchIno;
    } catch {
      return true;
    }
  }

  private startWatch(): void {
    let target: string | null = null;
    try {
      const resolution = resolveLedgerFiles(this.ledgerPath);
      target =
        resolution.mode === "file" && fs.existsSync(this.ledgerPath)
          ? this.ledgerPath
          : fs.existsSync(resolution.watchDir)
            ? resolution.watchDir
            : null;
    } catch {
      // The directory vanished or became unreadable while looking; the poll retries.
    }

    if (!target) return;

    try {
      const watcher = fs.watch(target, (eventType) => {
        if (this.closed) return;
        if (eventType === "rename") this.renamed = true;
        if (this.debounceTimer) clearTimeout(this.debounceTimer);
        this.debounceTimer = setTimeout(() => {
          this.debounceTimer = null;
          if (this.closed) return;
          // A watch follows the inode, not the path: after a replace or a delete and
          // recreate it would never fire again. Watch the path afresh before reading.
          if (this.renamed) {
            this.renamed = false;
            this.stopWatch();
            this.startWatch();
          }
          this.onChange();
        }, 25);
      });
      // inotify limits or a removed directory arrive as an `error` event, which
      // kills the process when nothing listens. The poll timer carries on.
      watcher.on("error", () => {
        watcher.close();
        if (this.watcher === watcher) {
          this.watcher = null;
          this.watchTarget = null;
          this.watchIno = null;
        }
      });
      this.watcher = watcher;
      this.watchTarget = target;
      try {
        this.watchIno = fs.statSync(target).ino;
      } catch {
        this.watchIno = null;
      }
    } catch {
      // Fall back to polling if fs.watch fails on missing/transient path
    }
  }

  private stopWatch(): void {
    this.watcher?.close();
    this.watcher = null;
    this.watchTarget = null;
    this.watchIno = null;
  }

  close(): void {
    this.closed = true;
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer);
      this.debounceTimer = null;
    }
    if (this.pollTimer) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
    this.stopWatch();
  }
}
