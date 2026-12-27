import crypto from "node:crypto";
import { createAssetResolver } from "./assets";
import { LedgerWatcher, ledgerFingerprint, readLedgerSnapshot, type LedgerSnapshot } from "./ledger";

const CSP_HEADER =
  "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'";

export interface BlocksServerOptions {
  session: string;
  origin: string;
  ledgerPath: string;
  port?: number;
  token?: string;
  webDistDir?: string;
  pollMs?: number;
  keepaliveMs?: number;
}

export interface BlocksServer {
  readonly port: number;
  readonly token: string;
  readonly url: string;
  readonly origin: string;
  stop(closeActiveConnections?: boolean): void;
}

function timingSafeEqualStr(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) return false;
  return crypto.timingSafeEqual(bufA, bufB);
}

function parseCookies(header: string | null): Record<string, string> {
  const out: Record<string, string> = {};
  if (!header) return out;
  for (const part of header.split(";")) {
    const idx = part.indexOf("=");
    if (idx <= 0) continue;
    const k = part.slice(0, idx).trim();
    const v = part.slice(idx + 1).trim();
    out[k] = v;
  }
  return out;
}

function securityHeaders(extra: Record<string, string> = {}): Record<string, string> {
  return {
    "Cache-Control": "no-store",
    "Content-Security-Policy": CSP_HEADER,
    "Referrer-Policy": "no-referrer",
    "X-Content-Type-Options": "nosniff",
    "X-Frame-Options": "DENY",
    ...extra,
  };
}

function jsonResponse(
  status: number,
  body: unknown,
  extraHeaders: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: securityHeaders({
      "Content-Type": "application/json; charset=utf-8",
      ...extraHeaders,
    }),
  });
}

// Covers every block: a row that completes an earlier block (same id, now with
// an exit) changes neither the count nor the last block, and clients would
// keep showing it as running.
export function snapshotSignature(snap: LedgerSnapshot): string {
  const digest = crypto.createHash("sha1").update(JSON.stringify(snap.blocks)).digest("hex");
  return `${snap.blocks.length}|${snap.skipped}|${snap.olderHistoryNotLoaded}|${snap.unreadable}|${digest}`;
}

export async function startBlocksServer(options: BlocksServerOptions): Promise<BlocksServer> {
  const token = options.token ?? crypto.randomBytes(32).toString("hex");
  const resolveAsset = createAssetResolver(options.webDistDir);
  const pollMs = options.pollMs ?? 500;
  const keepaliveMs = options.keepaliveMs ?? 15_000;

  // Taken before each read, so a write during the read is picked up next time.
  let currentFiles = ledgerFingerprint(options.ledgerPath);
  let currentSnapshot = readLedgerSnapshot(
    options.ledgerPath,
    options.session,
    options.origin,
  );
  let currentSig = snapshotSignature(currentSnapshot);
  const listeners = new Set<() => void>();
  // Cookies ignore the port, so each server names its own or panels log each other out.
  let cookieName = "rex_panel";

  const refresh = () => {
    try {
      // The poll runs twice a second; parsing megabytes each time is waste.
      const files = ledgerFingerprint(options.ledgerPath);
      if (files === currentFiles) return;
      const next = readLedgerSnapshot(
        options.ledgerPath,
        options.session,
        options.origin,
      );
      currentFiles = files;
      const nextSig = snapshotSignature(next);
      if (nextSig !== currentSig) {
        currentSnapshot = next;
        currentSig = nextSig;
        for (const fn of listeners) {
          fn();
        }
      }
    } catch {
      // Transient read error; retry on next event/poll
    }
  };

  function isApiAuthorized(
    req: Request,
    url: URL,
    allowQueryToken: boolean,
  ): { ok: true } | { ok: false; status: 401 | 403; error: string } {
    const headerToken = req.headers.get("x-rex-token");
    const panelHeader = req.headers.get("x-rex-panel");
    const cookies = parseCookies(req.headers.get("cookie"));
    const cookieToken = cookies[cookieName] ?? null;
    const queryToken = allowQueryToken ? url.searchParams.get("token") : null;

    if (allowQueryToken && queryToken !== null) {
      if (!timingSafeEqualStr(queryToken, token)) {
        return { ok: false, status: 401, error: "Invalid token." };
      }
      return { ok: true };
    }

    if (headerToken !== null) {
      if (!timingSafeEqualStr(headerToken, token)) {
        return { ok: false, status: 401, error: "Missing or invalid X-Rex-Token." };
      }
      if (panelHeader !== "1") {
        return { ok: false, status: 403, error: "Missing X-Rex-Panel header." };
      }
      return { ok: true };
    }

    if (cookieToken !== null && timingSafeEqualStr(cookieToken, token)) {
      if (allowQueryToken || panelHeader === "1") {
        return { ok: true };
      }
      return { ok: false, status: 403, error: "Missing X-Rex-Panel header." };
    }

    return { ok: false, status: 401, error: "Missing or invalid X-Rex-Token." };
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: options.port ?? 0,
    idleTimeout: 255,
    async fetch(req) {
      const url = new URL(req.url);
      const pathname = url.pathname;

      if (pathname === "/api/blocks" && req.method === "GET") {
        const auth = isApiAuthorized(req, url, false);
        if (!auth.ok) return jsonResponse(auth.status, { error: auth.error });
        refresh();
        return jsonResponse(200, currentSnapshot);
      }

      if (pathname === "/api/events" && req.method === "GET") {
        const auth = isApiAuthorized(req, url, true);
        if (!auth.ok) return jsonResponse(auth.status, { error: auth.error });

        let closed = false;
        let keepaliveTimer: ReturnType<typeof setInterval> | null = null;
        let controller: ReadableStreamDefaultController<Uint8Array> | null = null;
        let lastSig = "";
        const encoder = new TextEncoder();

        const cleanup = () => {
          if (closed) return;
          closed = true;
          if (keepaliveTimer) clearInterval(keepaliveTimer);
          listeners.delete(flush);
        };

        // A client that has not taken the last chunk gets nothing more until it does
        // (`pull`), and then only the newest snapshot. Queueing each one would grow
        // without limit behind a stalled client.
        const flush = () => {
          if (closed || !controller || currentSig === lastSig) return;
          if ((controller.desiredSize ?? 0) <= 0) return;
          lastSig = currentSig;
          try {
            controller.enqueue(encoder.encode(`data: ${JSON.stringify(currentSnapshot)}\n\n`));
          } catch {
            cleanup();
          }
        };

        req.signal.addEventListener("abort", cleanup);

        const stream = new ReadableStream<Uint8Array>({
          start(c) {
            controller = c;
            refresh();
            listeners.add(flush);
            flush();

            keepaliveTimer = setInterval(() => {
              if (closed || (c.desiredSize ?? 0) <= 0) return;
              try {
                c.enqueue(encoder.encode(": keepalive\n\n"));
              } catch {
                cleanup();
              }
            }, keepaliveMs);
          },
          pull() {
            flush();
          },
          cancel() {
            cleanup();
          },
        });

        return new Response(stream, {
          status: 200,
          headers: securityHeaders({
            "Content-Type": "text/event-stream; charset=utf-8",
            Connection: "keep-alive",
          }),
        });
      }

      if (pathname.startsWith("/api/")) {
        return jsonResponse(404, { error: "Not found." });
      }

      if (req.method !== "GET" && req.method !== "HEAD") {
        return new Response("Method Not Allowed", { status: 405, headers: securityHeaders() });
      }

      if (pathname === "/") {
        const queryToken = url.searchParams.get("token");
        const headerToken = req.headers.get("x-rex-token");
        const cookies = parseCookies(req.headers.get("cookie"));
        const cookieToken = cookies[cookieName] ?? null;
        const provided = queryToken ?? headerToken ?? cookieToken;
        if (!provided || !timingSafeEqualStr(provided, token)) {
          return new Response("Unauthorized", { status: 401, headers: securityHeaders() });
        }
        const asset = resolveAsset("/");
        if (!asset) {
          return new Response("Not Found", { status: 404, headers: securityHeaders() });
        }
        const headers = securityHeaders({
          "Content-Type": asset.mime,
          "Set-Cookie": `${cookieName}=${token}; Path=/; HttpOnly; SameSite=Strict`,
        });
        return new Response(req.method === "HEAD" ? null : (asset.body as BodyInit), {
          status: 200,
          headers,
        });
      }

      const asset = resolveAsset(pathname);
      if (!asset) {
        return new Response("Not Found", { status: 404, headers: securityHeaders() });
      }
      return new Response(req.method === "HEAD" ? null : (asset.body as BodyInit), {
        status: 200,
        headers: securityHeaders({ "Content-Type": asset.mime }),
      });
    },
  });

  // After the bind: a port in use makes `Bun.serve` throw, and a watcher already
  // started by then would keep its timers (and the process) alive.
  let watcher: LedgerWatcher;
  try {
    watcher = new LedgerWatcher(options.ledgerPath, refresh, pollMs);
  } catch (err) {
    server.stop(true);
    throw err;
  }

  const port = server.port ?? 0;
  cookieName = `rex_panel_${port}`;
  const originUrl = `http://127.0.0.1:${port}`;
  const url = `${originUrl}/?token=${token}`;

  return {
    port,
    token,
    url,
    origin: originUrl,
    stop(closeActiveConnections = true) {
      watcher.close();
      listeners.clear();
      server.stop(closeActiveConnections);
    },
  };
}
