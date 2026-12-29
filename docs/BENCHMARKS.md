# Benchmarks and Performance Budgets

This document defines reproducible performance targets and measurement harnesses for `rex-blocks` across the Lua plugin entrypoint, the Rust TUI sidecar (`src/`), and the Bun + PixelGUI server (`packages/rex-blocks-pixel`).

## Performance Budgets

| Subsystem | Metric | Target (p50) | Budget (p95 / Max) | Governing Implementation |
| --- | --- | --- | --- | --- |
| Lua action (`blocks_open`) | Action dispatch to `new_split` / `new_layer` return (including `--version` probe) | <= 30 ms | <= 150 ms (Rex key-bind limit: 5 s; action limit: 30 s) | `lua/rex_blocks.lua` (`M.resolve_binary`, `M.resolve_origin`, `rex.exec`) |
| Lua action (`blocks_pick`) | `rex-blocks --list --json --limit 500` + `M.pick_items` formatting | <= 40 ms | <= 200 ms | `lua/rex_blocks.lua` (`M.pick_items`), `src/main.rs` (`list`) |
| TUI cold start (8 MiB / 20k entries) | Process launch -> initial `Ledger::poll` -> first frame | <= 80 ms | <= 250 ms | `src/ledger.rs` (`INITIAL_CAP = 8 MiB`, `INITIAL_FILES = 3`), `src/app.rs` (`MAX_ENTRIES = 20_000`) |
| Incremental tail latency | Ledger `O_APPEND` write -> `notify` wakeup -> TUI redraw | <= 25 ms | <= 1,050 ms (polling fallback: 1 s) | `src/main.rs` (`notify` + 250 ms `event::poll` + 1 s fallback) |
| TUI list keypress / draw | `j`/`k` navigation or filter toggle over 20,000 entries | <= 2 ms | <= 16 ms (60 fps frame budget) | `src/app.rs` (`vis_cache`), `src/ui.rs` (virtualized `list` slice) |
| Fuzzy search keystroke (`/`) | `nucleo-matcher` scan over 20,000 entries (`cmd` + `cwd`) | <= 15 ms | <= 50 ms | `src/app.rs` (`compute_visible`) |
| Detail live-capture wrap | `wrap_all` over 100k-line `rex capture` (cached per pane width) | <= 120 ms (first wrap); <= 1 ms (cached scroll) | <= 350 ms (first wrap); <= 8 ms (cached scroll) | `src/ui.rs` (`detail_window`, `Wrapped`), `src/slice.rs` (`slice_after_command`) |
| Re-run staging round trip | `pane_state` + clear + capture + write + capture + `\r` | ~450 ms (2 x `SETTLE = 200ms` + 5 `rex` calls) | <= 1,200 ms (`RUN_TIMEOUT = 10s` hard ceiling) | `src/rex.rs` (`Rex::rerun`, `Rex::stage`) |
| PixelGUI server idle poll | `ledgerFingerprint` check on 3 unchanged day files (500 ms interval) | <= 0.5 ms | <= 2 ms | `packages/rex-blocks-pixel/src/server.ts`, `ledger.ts` (`ledgerFingerprint`) |
| PixelGUI SSE push latency | Ledger write -> `fs.watch` (25 ms debounce) -> SSE `data:` frame | <= 45 ms | <= 550 ms (500 ms poll fallback) | `packages/rex-blocks-pixel/src/ledger.ts` (`LedgerWatcher`), `server.ts` (`/api/events`) |
| Memory footprint (TUI sidecar) | Steady-state RSS with 20,000 entries loaded (no 100k live capture open) | <= 35 MiB | <= 75 MiB | `src/app.rs` (`MAX_ENTRIES = 20_000`), `src/ledger.rs` (`SNIPPET_MAX = 16 KiB`, `MAX_LINE = 256 KiB`) |
| Memory footprint (PixelGUI server) | Steady-state RSS of `rex-blocks-pixel serve` (excluding Electron) | <= 65 MiB | <= 130 MiB | `packages/rex-blocks-pixel/src/server.ts`, `ledger.ts` |

## Harness Prerequisites

Keep all benchmark scratch files out of RAM-backed `/tmp`:

```sh
export TMPDIR="$HOME/.cache/rex-blocks/bench"
mkdir -p "$TMPDIR"
```

Build release artifacts before measuring (never benchmark debug builds):

```sh
cargo build --locked --release
(cd packages/rex-blocks-pixel-web && bun install --frozen-lockfile && bun run build)
(cd packages/rex-blocks-pixel && bun install --frozen-lockfile --ignore-scripts && bun run build)
```

## Reproducible Benchmark Harnesses

### 1. Synthetic Ledger Generator (50k Rows, 3 Day Files)

Generates realistic `v: 1` `rex-ledger` JSONL files matching `fixtures/hook-ledger/commands/*.jsonl`, including mixed exits, human/agent actors, and realistic command lengths:

```sh
python3 - <<'PY'
import json, os, pathlib, time

root = pathlib.Path(os.environ["TMPDIR"]) / "bench-ledger" / "commands"
root.mkdir(parents=True, exist_ok=True)
base_ts = 1795400000000
for day_idx, day in enumerate(["2026-11-22", "2026-11-23", "2026-11-24"]):
    p = root / f"{day}.jsonl"
    with p.open("w", encoding="utf-8") as f:
        for i in range(17_000):
            n = day_idx * 17_000 + i
            row = {
                "v": 1,
                "kind": "command",
                "id": f"bench.1000.{base_ts + n * 100}",
                "ts": base_ts + n * 100,
                "dur_ms": (n % 450) + 1,
                "exit": 0 if n % 7 else 1,
                "cmd": f"cargo test -p module_{n % 64} -- case_{n}",
                "trunc": False,
                "cwd": f"/workspace/project/crates/mod_{n % 32}",
                "host": "bench",
                "session": "session:bench",
                "block": "block:bench-origin" if n % 2 == 0 else "block:other",
                "actor": "agent" if n % 5 == 0 else "human",
            }
            f.write(json.dumps(row) + "\n")
print(f"Wrote 51,000 rows across 3 day files under {root}")
PY
```

### 2. Cold Load + Filter + JSON Serialization Latency (`--list`)

Measures `Ledger::poll`, `for_origin`, `settle`, filtering, and output emission (`--list` and `--list --json --limit 500`):

```sh
python3 - <<'PY'
import os, statistics, subprocess, time

bin_path = "./target/release/rex-blocks"
ledger = os.path.join(os.environ["TMPDIR"], "bench-ledger")

for label, extra in [
    ("list-tsv-all", ["--list"]),
    ("list-json-500", ["--list", "--json", "--limit", "500"]),
    ("list-failed-agent", ["--list", "--failed", "--agent"]),
]:
    times = []
    for _ in range(15):
        t0 = time.perf_counter()
        subprocess.run(
            [bin_path, "--session", "session:bench", "--origin", "block:bench-origin", "--ledger", ledger, *extra],
            stdout=subprocess.DEVNULL,
            check=True,
        )
        times.append((time.perf_counter() - t0) * 1000)
    times.sort()
    p50 = statistics.median(times)
    p95 = times[int(len(times) * 0.95) - 1]
    print(f"{label:20s} p50={p50:6.2f}ms  p95={p95:6.2f}ms  max={max(times):6.2f}ms")
PY
```

### 3. Existing Rust Stress Unit Tests (50k Load + Concurrent Tailer + Virtualized List)

`rex-blocks` already ships deterministic correctness-and-scale tests in `src/ledger.rs`, `src/app.rs`, and `src/ui.rs`. Time them in release mode to track regressions in parsing, fuzzy filtering, and virtualized rendering:

```sh
cargo test --locked --release -- --nocapture \
  tail_reads_appends_from_a_concurrent_writer_intact \
  drawing_only_nearby_rows_shows_what_drawing_all_of_them_would
```

### 4. PixelGUI Loopback API and SSE Push Latency

Measures `GET /api/blocks` latency and end-to-end append-to-SSE notification latency against `packages/rex-blocks-pixel/dist/rex-blocks-pixel serve`:

```sh
bun -e '
import fs from "node:fs";
import path from "node:path";

const ledgerDir = path.join(process.env.TMPDIR!, "bench-ledger");
const dayFile = path.join(ledgerDir, "commands", "2026-11-24.jsonl");
const proc = Bun.spawn(
  [
    "./packages/rex-blocks-pixel/dist/rex-blocks-pixel",
    "serve",
    "--session", "session:bench",
    "--origin", "block:bench-origin",
    "--ledger", ledgerDir,
  ],
  { stdout: "pipe", stderr: "inherit" },
);

const reader = proc.stdout.getReader();
const { value } = await reader.read();
const info = JSON.parse(new TextDecoder().decode(value).trim()) as { origin?: string; url: string; token: string; port: number };
const base = `http://127.0.0.1:${info.port}`;

const apiTimes: number[] = [];
for (let i = 0; i < 20; i++) {
  const t0 = performance.now();
  const res = await fetch(`${base}/api/blocks`, {
    headers: { "X-Rex-Token": info.token, "X-Rex-Panel": "1" },
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  await res.arrayBuffer();
  apiTimes.push(performance.now() - t0);
}
apiTimes.sort((a, b) => a - b);
console.log(`GET /api/blocks p50=${apiTimes[10].toFixed(2)}ms p95=${apiTimes[18].toFixed(2)}ms`);

// SSE push latency
const sseRes = await fetch(`${base}/api/events?token=${info.token}`);
const sseReader = sseRes.body!.getReader();
await sseReader.read(); // consume initial snapshot
const tWrite = performance.now();
fs.appendFileSync(
  dayFile,
  JSON.stringify({
    v: 1, kind: "command", id: `bench.sse.${Date.now()}`, ts: Date.now(),
    dur_ms: 5, exit: 0, cmd: "echo sse-bench", trunc: false,
    cwd: "/workspace", session: "session:bench", block: "block:bench-origin", actor: "human",
  }) + "\n",
);
await sseReader.read();
console.log(`SSE append->event latency=${(performance.now() - tWrite).toFixed(2)}ms`);
proc.kill();
'
```

### 5. Memory Footprint Profiling

Capture peak RSS on Linux (`/usr/bin/time -v`) or macOS (`/usr/bin/time -l`) during cold `--list` load and against a live `rex-blocks-pixel serve` PID (`ps -o rss= -p <pid>`):

```sh
# macOS: "maximum resident set size" (bytes)
# Linux: "Maximum resident set size (kbytes)"
/usr/bin/time -l ./target/release/rex-blocks \
  --session session:bench --origin block:bench-origin \
  --ledger "$TMPDIR/bench-ledger" --list > /dev/null
```

## Regression Tracking Rules

- Report host OS, CPU model, Rust version (`rustc -V`), Bun version (`bun -v`), Rex version (`rex version`), and fixture row count alongside any benchmark numbers in PR descriptions.
- Any change to `src/ledger.rs`, `src/app.rs`, `src/ui.rs`, `src/slice.rs`, or `packages/rex-blocks-pixel/src/{ledger,server}.ts` that increases p95 latency or RSS by more than 20% above the budgets above should document the tradeoff or optimize before merge.
