#!/usr/bin/env bun
import { execFileSync, spawn, spawnSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { defaultLedgerDir } from "./ledger";
import { startBlocksServer } from "./server";

const VERSION = "0.1.0";

const HELP_TEXT = `rex-blocks-pixel v${VERSION}

Usage:
  rex-blocks-pixel open --session <id> --origin <block> [--ledger <path>] [--transparent] [--theme <name>]
  rex-blocks-pixel serve --session <id> --origin <block> [--ledger <path>] [--port <n>] [--theme <name>]
  rex-blocks-pixel setup
  rex-blocks-pixel --help | --version

Commands:
  open    Start the local HTTP/SSE server and open the PixelGUI WebView window
  serve   Start the loopback HTTP/SSE server and print { url, token, port } JSON
  setup   Install @zenbu-labs/pixel Electron runtime into ~/.local/share/rex-pixel

Options:
  --session <id>     Rex session ID
  --origin <block>   Rex origin block ID
  --ledger <path>    Ledger directory or JSONL file (default: $REX_LEDGER_DIR or ~/.local/share/rex-ledger)
  --transparent      Enable transparent PixelGUI WebView window
  --theme <name>     Theme preset name (e.g. auto, dark, light, tokyo-night)
  --port <n>         Port for "serve" mode (default: 0 / ephemeral)
  -h, --help         Show this help message
  -v, --version      Show version
`;

export interface ParsedArgs {
  command: "open" | "serve" | "setup" | "help" | "version";
  session?: string;
  origin?: string;
  ledger?: string;
  transparent: boolean;
  theme?: string;
  port: number;
}

export function parseCliArgs(argv: string[]): ParsedArgs {
  if (argv.length === 0 || argv.includes("--help") || argv.includes("-h")) {
    return { command: "help", transparent: false, port: 0 };
  }
  if (argv.includes("--version") || argv.includes("-v")) {
    return { command: "version", transparent: false, port: 0 };
  }

  const cmd = argv[0];
  if (cmd === "setup") {
    return { command: "setup", transparent: false, port: 0 };
  }
  if (cmd !== "open" && cmd !== "serve") {
    throw new Error(`Unknown command "${cmd}". Run "rex-blocks-pixel --help" for usage.`);
  }

  let session: string | undefined;
  let origin: string | undefined;
  let ledger: string | undefined;
  let transparent = false;
  let theme: string | undefined;
  let port = 0;

  // A following option is not a value: `--session --transparent` would otherwise
  // name the session "--transparent" and drop the flag without a word.
  const missing = (i: number) => i + 1 >= argv.length || argv[i + 1].startsWith("--");

  for (let i = 1; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--session") {
      if (missing(i)) throw new Error("--session requires a value.");
      session = argv[++i];
    } else if (arg === "--origin") {
      if (missing(i)) throw new Error("--origin requires a value.");
      origin = argv[++i];
    } else if (arg === "--ledger") {
      if (missing(i)) throw new Error("--ledger requires a path.");
      // Empty (`--ledger "$UNSET"`) means not given; resolved as a path it is the current directory.
      ledger = argv[++i] || undefined;
    } else if (arg === "--transparent") {
      transparent = true;
    } else if (arg === "--theme") {
      if (missing(i)) throw new Error("--theme requires a theme name.");
      theme = argv[++i];
    } else if (arg === "--port") {
      if (missing(i)) throw new Error("--port requires a port number.");
      const raw = argv[++i];
      // Number() would take "", " ", "1e3" and "0x10".
      const parsed = /^\d{1,5}$/.test(raw) ? Number(raw) : NaN;
      if (!Number.isInteger(parsed) || parsed > 65535) {
        throw new Error(`Invalid port: ${argv[i]}`);
      }
      port = parsed;
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }

  if (!session) {
    throw new Error(`Missing --session <id> for "${cmd}".`);
  }
  if (!origin) {
    throw new Error(`Missing --origin <block> for "${cmd}".`);
  }

  return { command: cmd, session, origin, ledger, transparent, theme, port };
}

function findDirUpwards(startDir: string, predicate: (dir: string) => boolean): string | null {
  let dir = path.resolve(startDir);
  while (true) {
    if (predicate(dir)) return dir;
    const parent = path.dirname(dir);
    if (parent === dir) return null;
    dir = parent;
  }
}

export function getPixelBootstrapDir(): string {
  const dataHome = process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share");
  return path.join(dataHome, "rex-pixel");
}

export function getLegacyPixelBootstrapDir(): string {
  const dataHome = process.env.XDG_DATA_HOME || path.join(os.homedir(), ".local", "share");
  return path.join(dataHome, "rat-chat", "pixel");
}

function hasPixelPackage(pkgDir: string): boolean {
  return fs.existsSync(path.join(pkgDir, "dist", "bootstrap.js"));
}

// Not the current directory: `open` in an untrusted checkout would run its code.
// PIXEL_PACKAGE_DIR covers development setups.
export function findPixelPackageDir(
  roots: string[] = [path.dirname(process.execPath), import.meta.dir],
): string {
  if (process.env.PIXEL_PACKAGE_DIR) {
    return path.resolve(process.env.PIXEL_PACKAGE_DIR);
  }
  for (const start of roots) {
    const found = findDirUpwards(start, (dir) =>
      hasPixelPackage(path.join(dir, "node_modules", "@zenbu-labs", "pixel")),
    );
    if (found) {
      return path.join(found, "node_modules", "@zenbu-labs", "pixel");
    }
  }

  const extraCandidates = [
    path.join(getPixelBootstrapDir(), "node_modules", "@zenbu-labs", "pixel"),
    path.join(getLegacyPixelBootstrapDir(), "node_modules", "@zenbu-labs", "pixel"),
    path.join(os.homedir(), ".bun", "install", "global", "node_modules", "@zenbu-labs", "pixel"),
    "/opt/homebrew/lib/node_modules/@zenbu-labs/pixel",
    "/usr/local/lib/node_modules/@zenbu-labs/pixel",
  ];
  for (const candidate of extraCandidates) {
    if (hasPixelPackage(candidate)) {
      return candidate;
    }
  }

  throw new Error(
    "Could not locate @zenbu-labs/pixel runtime. Run `rex-blocks-pixel setup` or set PIXEL_PACKAGE_DIR / PIXEL_ELECTRON_APP.",
  );
}

function runSetup(): number {
  const dir = getPixelBootstrapDir();
  fs.mkdirSync(dir, { recursive: true });
  const manifestPath = path.join(dir, "package.json");
  if (!fs.existsSync(manifestPath)) {
    fs.writeFileSync(
      manifestPath,
      JSON.stringify(
        {
          name: "rex-pixel-runtime",
          private: true,
          trustedDependencies: ["@zenbu-labs/pixel"],
        },
        null,
        2,
      ) + "\n",
      "utf8",
    );
  }
  process.stdout.write(`Installing @zenbu-labs/pixel runtime into ${dir}...\n`);
  const res = spawnSync("bun", ["add", "@zenbu-labs/pixel"], {
    cwd: dir,
    stdio: "inherit",
  });
  if (res.status !== 0) {
    return res.status ?? 1;
  }
  const postinstall = path.join(dir, "node_modules", "@zenbu-labs", "pixel", "scripts", "postinstall.mjs");
  const marker = path.join(dir, "node_modules", "@zenbu-labs", "pixel", "electron", "dist", ".zenbu-electron-sha256");
  if (fs.existsSync(postinstall) && !fs.existsSync(marker)) {
    const postRes = spawnSync("node", [postinstall], { cwd: dir, stdio: "inherit" });
    if (postRes.status !== 0) {
      return postRes.status ?? 1;
    }
  }
  process.stdout.write("PixelGUI runtime is ready.\n");
  return 0;
}

function resolveAppExecutable(appPath: string): string {
  if (!appPath.endsWith(".app")) {
    if (!fs.existsSync(appPath)) {
      throw new Error(`PIXEL_ELECTRON_APP does not exist: ${appPath}`);
    }
    return appPath;
  }
  const plist = path.join(appPath, "Contents", "Info.plist");
  let executableName: string;
  try {
    executableName = execFileSync(
      "plutil",
      ["-extract", "CFBundleExecutable", "raw", "-o", "-", plist],
      { encoding: "utf8" },
    ).trim();
  } catch {
    throw new Error(`Invalid .app bundle (missing CFBundleExecutable in ${plist}).`);
  }
  const bin = path.join(appPath, "Contents", "MacOS", executableName);
  if (!fs.existsSync(bin)) {
    throw new Error(`Electron executable not found inside bundle: ${bin}`);
  }
  return bin;
}

function resolveElectronBinary(pixelPkgDir: string): string {
  const override = process.env.PIXEL_ELECTRON_APP;
  if (override) {
    return resolveAppExecutable(override);
  }
  const distDir = path.join(pixelPkgDir, "electron", "dist");
  const marker = path.join(distDir, ".zenbu-electron-sha256");
  const bin =
    process.platform === "darwin"
      ? path.join(distDir, "Electron.app", "Contents", "MacOS", "pixel")
      : path.join(distDir, "pixel");

  if (!fs.existsSync(marker) || !fs.existsSync(bin)) {
    throw new Error(
      `PixelGUI Electron binary is not installed at ${distDir}.\n` +
        `Run \`node ${path.join(pixelPkgDir, "scripts", "postinstall.mjs")}\` or set PIXEL_ELECTRON_APP=/path/to/Electron.app.`,
    );
  }
  return bin;
}

function resolvePixelAppEntry(): string {
  const candidates = [
    path.join(path.dirname(process.execPath), "pixel-app.js"),
    path.resolve(import.meta.dir, "../dist/pixel-app.js"),
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error(
    "Could not find dist/pixel-app.js. Run `bun run build` in packages/rex-blocks-pixel first.",
  );
}

function isExecutableFile(filePath: string): boolean {
  try {
    if (!fs.statSync(filePath).isFile()) return false;
    fs.accessSync(filePath, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

export function findJsRuntime(): string | null {
  const pathDirs = (process.env.PATH ?? "")
    .split(path.delimiter)
    .filter((dir) => dir.length > 0);
  for (const dir of pathDirs) {
    for (const bin of ["bun", "node"]) {
      const candidate = path.join(dir, bin);
      if (isExecutableFile(candidate)) return candidate;
    }
  }

  const home = os.homedir();
  const fallbacks = [
    path.join(home, ".bun", "bin", "bun"),
    "/opt/homebrew/bin/bun",
    "/opt/homebrew/bin/node",
    "/usr/local/bin/node",
    path.join(home, ".local", "share", "mise", "shims", "bun"),
    path.join(home, ".local", "share", "mise", "shims", "node"),
  ];
  for (const candidate of fallbacks) {
    if (isExecutableFile(candidate)) return candidate;
  }
  return null;
}

export function resolvePixelBinPath(pixelPkgDir: string): string | null {
  const binPath = path.join(pixelPkgDir, "dist", "bin.js");
  return fs.existsSync(binPath) ? binPath : null;
}

/** The window process, so that a signal to this one does not orphan it. */
let hostChild: ChildProcess | null = null;

async function runPixelHost(bridgeUrl: string, transparent: boolean, theme?: string): Promise<number> {
  const pixelPkgDir = findPixelPackageDir();
  const entry = resolvePixelAppEntry();

  const env: Record<string, string | undefined> = {
    ...process.env,
    REX_BLOCKS_URL: bridgeUrl,
    REX_BLOCKS_TRANSPARENT: transparent ? "1" : "0",
    ...(theme ? { REX_BLOCKS_THEME: theme } : {}),
  };
  delete env.ELECTRON_RUN_AS_NODE;

  // The URL carries the access token, so it goes in the environment (REX_BLOCKS_URL)
  // only: any local user can read a process's arguments.
  const extraArgs: string[] = [];
  if (transparent) extraArgs.push("--transparent");
  if (theme) extraArgs.push("--theme", theme);
  const pixelBin = resolvePixelBinPath(pixelPkgDir);
  const jsRuntime = findJsRuntime();

  if (pixelBin && jsRuntime) {
    const child = spawn(
      jsRuntime,
      [pixelBin, entry, "--", ...extraArgs],
      {
        stdio: "inherit",
        env,
      },
    );
    hostChild = child;
    return new Promise<number>((resolve, reject) => {
      child.on("error", (err) => reject(err));
      child.on("close", (code, signal) => {
        resolve(code ?? (signal ? 128 : 0));
      });
    });
  }

  const electronBin = resolveElectronBinary(pixelPkgDir);
  const bootstrap = path.join(pixelPkgDir, "dist", "bootstrap.js");

  if (process.stdin.isTTY && !env.PIXEL_TTY) {
    try {
      const ttyPath = execFileSync("tty", {
        stdio: ["inherit", "pipe", "ignore"],
        encoding: "utf8",
      }).trim();
      if (ttyPath.startsWith("/dev/")) {
        env.PIXEL_TTY = ttyPath;
      }
    } catch {
      // Ignore if tty lookup fails
    }
  }

  const stateHome = process.env.XDG_STATE_HOME || path.join(os.homedir(), ".local", "state");
  const logDir = path.join(stateHome, "pixel", "logs");
  fs.mkdirSync(logDir, { recursive: true });
  const logPath = path.join(logDir, "rex-blocks-pixel.stderr.log");
  const stderrFd = fs.openSync(logPath, "a");
  let stderrClosed = false;
  const closeStderr = () => {
    if (!stderrClosed) {
      stderrClosed = true;
      try {
        fs.closeSync(stderrFd);
      } catch {
        // Ignore close errors
      }
    }
  };

  try {
    const child = spawn(
      electronBin,
      [bootstrap, entry, ...extraArgs],
      {
        stdio: ["inherit", "inherit", stderrFd],
        env,
      },
    );

    hostChild = child;
    return await new Promise<number>((resolve, reject) => {
      child.on("error", (err) => {
        closeStderr();
        reject(err);
      });
      child.on("close", (code, signal) => {
        closeStderr();
        resolve(code ?? (signal ? 128 : 0));
      });
    });
  } finally {
    closeStderr();
  }
}

async function main(): Promise<number> {
  const parsed = parseCliArgs(process.argv.slice(2));
  if (parsed.command === "help") {
    process.stdout.write(HELP_TEXT);
    return 0;
  }
  if (parsed.command === "version") {
    process.stdout.write(`rex-blocks-pixel ${VERSION}\n`);
    return 0;
  }
  if (parsed.command === "setup") {
    return runSetup();
  }

  const ledgerPath = parsed.ledger ?? defaultLedgerDir();
  const server = await startBlocksServer({
    session: parsed.session!,
    origin: parsed.origin!,
    ledgerPath,
    port: parsed.port,
  });

  const shutdown = () => {
    hostChild?.kill("SIGTERM");
    server.stop(true);
  };

  for (const [signal, code] of [["SIGHUP", 129], ["SIGINT", 130], ["SIGTERM", 143]] as const) {
    process.on(signal, () => {
      shutdown();
      process.exit(code);
    });
  }

  if (parsed.command === "serve") {
    process.stdout.write(
      JSON.stringify({ url: server.url, token: server.token, port: server.port }) + "\n",
    );
    await new Promise(() => {
      // Keep running until SIGINT / SIGTERM
    });
    return 0;
  }

  try {
    return await runPixelHost(server.url, parsed.transparent, parsed.theme);
  } finally {
    shutdown();
  }
}

if (import.meta.main) {
  main().then(
    (code) => process.exit(code),
    (err) => {
      process.stderr.write(`rex-blocks-pixel: ${err instanceof Error ? err.message : String(err)}\n`);
      process.exit(1);
    },
  );
}
