# Security Policy

## Reporting a Vulnerability

Please report security vulnerabilities privately through GitHub Security Advisories:

- **Report URL**: https://github.com/andrew-bierman/rex-blocks/security/advisories/new

Do not open public GitHub issues for suspected vulnerabilities involving command execution, shell injection, clipboard or terminal escape injection, or local server authentication bypasses. Include reproduction steps, affected commit or release tag, platform/Rex version, and any relevant ledger or capture samples (with real secrets scrubbed).

## Supported Versions

Security fixes are applied on `main` and released via automated semantic version tags (`v*`) once CI and PixelGUI workflows pass. Only the latest release tag and `main` are supported.

## Threat Model

`rex-blocks` is a **local-first** Rex plugin running under the invoking user's OS account. It has no remote backend, cloud sync, or multi-user authentication layer. Its primary trust boundaries are:

1. **Untrusted ledger contents vs. origin pane command execution**: command strings and working directories read from `rex-ledger` JSONL files (which may contain output from agent sessions, untrusted repositories, truncated commands, redacted secrets, ANSI escapes, or Unicode spoofing characters) crossing into the origin shell pane via `rex-blocks` re-run (`r`) or `blocks_pick` (`--type-command`).
2. **Rex control boundary**: IPC between the Lua plugin (`lua/rex_blocks.lua`), the Rust sidecar (`src/rex.rs`), and the Rex server over the local Rex control socket via the `rex` CLI.
3. **Loopback HTTP/SSE surface (`rex-blocks-pixel`)**: the local web server started by `packages/rex-blocks-pixel/src/server.ts` serving ledger data to the PixelGUI Electron WebView.
4. **Local filesystem and environment paths**: `PATH` resolution, ledger directories, `bookmarks.json` symlinks/locks, and `wl-copy` subprocess invocation.

Out of scope: an attacker who already has arbitrary code execution under the same local user account (who can directly read the ledger, invoke `rex`, or inspect user processes).

## Security Controls and Invariants

### Shell / Pane Command Execution Hardening

- **No silent execution**: `blocks_pick` only types commands without Enter; TUI re-run (`r`) requires explicit `y`/`Enter` confirmation against a pinned `(cmd, cwd)` tuple (`App::pending_rerun`) so newly arriving ledger rows cannot swap the command under the cursor.
- **Dangerous command rejection (`src/ledger.rs`, `src/app.rs`, `src/rex.rs`, `src/main.rs`)**:
  - Refuses commands marked `trunc: true` by the hook (`cmd_truncated`), containing `[REDACTED]` (`cmd_redacted`), or containing replacement characters `\u{FFFD}` from invalid UTF-8 (`cmd_garbled`).
  - Refuses control characters (`\r`, `\n`, ESC, etc.) and invisible/bidirectional spoofing characters (`is_invisible`, covering soft hyphens, zero-width spaces, bidi overrides/isolates `U+2028..=U+202E`, `U+2060..=U+206F`, Hangul fillers, and Unicode tag characters `U+E0000..=U+E0FFF`) both before prompt staging and in `--list --json`.
  - Ignores bracketed paste (`App::handle_paste`) outside Search mode and ignores modified Ctrl/Alt keys during confirmation so pasted text (e.g., `"library"`) cannot trigger `r` followed by `y`.
- **Foreground process and prompt readback verification (`src/rex.rs`)**:
  - Calls `rex block call process` and refuses to write unless `child.pid == foreground.pid` and `foreground.name` is an allowlisted shell (`is_shell`).
  - Clears the prompt (`Ctrl+E Ctrl+U`), verifies the resulting line matches an empty shell prompt (`looks_like_empty_prompt`, rejecting continuation prompts like `dquote>` and `read` prompts), types the command, reads the screen back, and sends `\r` only if `typed_matches(&blank, &typed, cmd)` succeeds; any failure clears the line again.
- **Residual race window**: reading the prompt line back and writing `\r` are two separate `rex` CLI calls (`docs/LIMITATIONS.md`). Keystrokes typed into the origin pane during that ~200 ms window would execute alongside the staged command.

### Rex Socket and Subprocess Trust Boundary

- **Empty target rejection**: both `lua/rex_blocks.lua` (`M.resolve_origin`) and `src/main.rs` (`NonEmptyStringValueParser`) reject empty `--origin` / `--session` / `block=""` values because Rex otherwise targets the currently focused pane.
- **Cross-session isolation**: `blocks_open` refuses to mutate layout in a session other than `ctx.session_id`, and `for_origin` drops ledger entries whose `session` does not match `--session`.
- **Direct `argv` execution (no shell interpolation)**: `lua/rex_blocks.lua` invokes binaries with array `argv` via `rex.exec` and `rex.layout.block`; `src/rex.rs` and `src/clip.rs` spawn `rex` and `wl-copy` via `std::process::Command` without `/bin/sh -c`, passing `--type-command=<CMD>` as a single option token to prevent hyphen-prefixed commands from being parsed as flags.
- **Process-group timeouts**: `src/rex.rs` places each `rex` child in its own process group and kills the group after `10s` (`1s` on quit focus); `src/clip.rs` enforces a `3s` timeout on `wl-copy`.

### Terminal Escape and Clipboard Safety

- **Snippet sanitization**: `src/ledger.rs` (`sanitize`) and `packages/rex-blocks-pixel/src/ledger.ts` (`stripAnsiAndControl`) strip ANSI CSI/OSC/ESC sequences and control bytes, replace invisible/bidi code points with `\u{FFFD}`, and cap snippets at `16 KiB`.
- **TSV output escaping**: `rex-blocks --list` escapes unsafe characters (`tsv_field`) so recorded output cannot inject terminal escape sequences or break row framing.
- **OSC 52 bounding**: `src/clip.rs` base64-encodes clipboard payloads inside `ESC ] 52 ; c ; <b64> ESC \` (preventing raw escape injection) and refuses payloads larger than `100,000` bytes.

### Loopback PixelGUI Server and Electron Hardening

- **Loopback-only binding**: `packages/rex-blocks-pixel/src/server.ts` binds exclusively to `127.0.0.1`.
- **Per-instance token authentication & CSRF defense**: generates a 256-bit random token (`crypto.randomBytes(32)`), compares tokens using `crypto.timingSafeEqual`, scopes the `HttpOnly; SameSite=Strict` session cookie by port (`rex_panel_<port>`), and requires the custom `X-Rex-Panel: 1` header on API requests (preventing cross-origin form/fetch CSRF from browser tabs).
- **Token secrecy in process list**: `packages/rex-blocks-pixel/src/cli.ts` passes the tokenized bridge URL to the Pixel host via `REX_BLOCKS_URL` in the child environment rather than CLI arguments so other local users inspecting `ps` cannot read the token.
- **Strict response headers and WebView policy**: every HTTP response sets `Content-Security-Policy: default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'`, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, and `Cache-Control: no-store`. `pixel-app.tsx` sets `onOpenWindow="deny"`.
- **No CWD code loading**: `findPixelPackageDir` deliberately excludes `process.cwd()` when searching for `@zenbu-labs/pixel` so running `rex-blocks-pixel open` inside an untrusted repository cannot execute attacker-supplied `node_modules`.

### Filesystem, Path, and Dependency Hygiene

- **Symlink-aware atomic bookmark writes**: `src/bookmarks.rs` canonicalizes symlinked `bookmarks.json` targets, holds an advisory `bookmarks.lock`, writes to a PID-scoped sibling temp file, renames atomically, and cleans up temp files on error.
- **Memory & file-size caps**: single ledger lines are capped at `256 KiB`, initial load at `8 MiB` across at most `3` day files, and retained entries at `20,000`.
- **Pinned dependencies and verified downloads**: Rust builds use `--locked` against `Cargo.lock` and a pinned toolchain (`rust-toolchain.toml`); PixelGUI installs use `--frozen-lockfile` (`--ignore-scripts` in `rex-blocks-pixel`); CI verifies the downloaded `rex` tarball against a pinned SHA-256 checksum.
