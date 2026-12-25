export type ActorKind = "human" | "agent" | "unknown";

export type FilterMode = "all" | "failed" | "agent" | "human";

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
  /** The ledger hook cut the command; absent from servers that predate the field. */
  cmdTruncated?: boolean;
}

export interface BlocksSnapshot {
  session: string;
  origin: string;
  blocks: BlockEntry[];
  skipped: number;
  olderHistoryNotLoaded: boolean;
  /** Ledger files that could not be read; absent from servers that predate the field. */
  unreadable?: number;
}
