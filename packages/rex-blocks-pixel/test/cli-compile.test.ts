import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  findJsRuntime,
  findPixelPackageDir,
  getLegacyPixelBootstrapDir,
  getPixelBootstrapDir,
  parseCliArgs,
  resolvePixelBinPath,
} from "../src/cli";
import {
  buildTerminalThemePayload,
  buildWebViewSrc,
  parsePixelAppConfig,
} from "../src/pixel-config";
import { makeTheme } from "../node_modules/@zenbu-labs/pixel/dist/theme";

const BINARY_PATH = path.resolve(import.meta.dir, "../dist/rex-blocks-pixel");
const REPO_ROOT = path.resolve(import.meta.dir, "../../..");
const LEGACY_FIXTURE = path.join(REPO_ROOT, "fixtures", "ledger.jsonl");

describe("compiled dist/rex-blocks-pixel binary", () => {
  test("dist/rex-blocks-pixel --help and --version work", async () => {
    expect(fs.existsSync(BINARY_PATH)).toBe(true);

    const helpProc = Bun.spawn([BINARY_PATH, "--help"], {
      stdout: "pipe",
      stderr: "pipe",
    });
    const helpOut = await new Response(helpProc.stdout).text();
    const helpCode = await helpProc.exited;
    expect(helpCode).toBe(0);
    expect(helpOut).toContain("Usage:");
    expect(helpOut).toContain("rex-blocks-pixel serve");

    const verProc = Bun.spawn([BINARY_PATH, "--version"], {
      stdout: "pipe",
      stderr: "pipe",
    });
    const verOut = await new Response(verProc.stdout).text();
    const verCode = await verProc.exited;
    expect(verCode).toBe(0);
    expect(verOut.trim()).toContain("rex-blocks-pixel");
  });

  test("dist/rex-blocks-pixel serve prints JSON and serves /api/blocks", async () => {
    const proc = Bun.spawn(
      [
        BINARY_PATH,
        "serve",
        "--session",
        "session:01",
        "--origin",
        "block:01-origin",
        "--ledger",
        LEGACY_FIXTURE,
      ],
      { stdout: "pipe", stderr: "pipe" },
    );

    try {
      const reader = proc.stdout.getReader();
      const decoder = new TextDecoder();
      let line = "";
      while (!line.includes("\n")) {
        const { done, value } = await reader.read();
        if (done) break;
        line += decoder.decode(value, { stream: true });
      }
      reader.releaseLock();

      const info = JSON.parse(line.trim()) as { url: string; token: string; port: number };
      expect(info.port).toBeGreaterThan(0);
      expect(info.token.length).toBe(64);
      expect(info.url).toContain(`http://127.0.0.1:${info.port}/?token=${info.token}`);

      const res = await fetch(`http://127.0.0.1:${info.port}/api/blocks`, {
        headers: {
          "X-Rex-Token": info.token,
          "X-Rex-Panel": "1",
        },
      });
      expect(res.status).toBe(200);
      const body = (await res.json()) as { origin: string; blocks: unknown[] };
      expect(body.origin).toBe("block:01-origin");
      expect(body.blocks.length).toBe(7);
    } finally {
      proc.kill("SIGTERM");
      await proc.exited;
    }
  });

  test("parseCliArgs and findPixelPackageDir respect PIXEL_PACKAGE_DIR and XDG_DATA_HOME", () => {
    expect(parseCliArgs(["setup"]).command).toBe("setup");
    const openArgs = parseCliArgs(["open", "--session", "S", "--origin", "B", "--transparent", "--theme", "tokyo-night"]);
    expect(openArgs.command).toBe("open");
    expect(openArgs.transparent).toBe(true);
    expect(openArgs.theme).toBe("tokyo-night");

    const serveArgs = parseCliArgs(["serve", "--session", "S", "--origin", "B", "--theme", "nord"]);
    expect(serveArgs.command).toBe("serve");
    expect(serveArgs.theme).toBe("nord");

    // `--ledger "$UNSET"` means the default ledger, not the current directory.
    expect(parseCliArgs(["serve", "--session", "S", "--origin", "B", "--ledger", ""]).ledger).toBeUndefined();

    expect(() => parseCliArgs(["open", "--session", "S", "--origin", "B", "--theme"])).toThrow(
      "--theme requires a theme name.",
    );

    const prevPkgDir = process.env.PIXEL_PACKAGE_DIR;
    const prevXdg = process.env.XDG_DATA_HOME;
    try {
      process.env.PIXEL_PACKAGE_DIR = "/Users/andrewbierman/.cache/rex-pixel/custom-pkg";
      expect(findPixelPackageDir()).toBe("/Users/andrewbierman/.cache/rex-pixel/custom-pkg");
      delete process.env.PIXEL_PACKAGE_DIR;

      process.env.XDG_DATA_HOME = "/Users/andrewbierman/.cache/rex-pixel/xdg-test";
      expect(getPixelBootstrapDir()).toBe(
        "/Users/andrewbierman/.cache/rex-pixel/xdg-test/rex-pixel",
      );
      expect(getLegacyPixelBootstrapDir()).toBe(
        "/Users/andrewbierman/.cache/rex-pixel/xdg-test/rat-chat/pixel",
      );
    } finally {
      if (prevPkgDir !== undefined) process.env.PIXEL_PACKAGE_DIR = prevPkgDir;
      else delete process.env.PIXEL_PACKAGE_DIR;
      if (prevXdg !== undefined) process.env.XDG_DATA_HOME = prevXdg;
      else delete process.env.XDG_DATA_HOME;
    }
  });

  test("findPixelPackageDir prefers <xdg>/rex-pixel over <xdg>/rat-chat/pixel", () => {
    const prevPkgDir = process.env.PIXEL_PACKAGE_DIR;
    const prevXdg = process.env.XDG_DATA_HOME;
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    const tmpXdg = fs.mkdtempSync(path.join(cacheBase, "rex-pixel-xdg-"));
    try {
      delete process.env.PIXEL_PACKAGE_DIR;
      process.env.XDG_DATA_HOME = tmpXdg;

      const sharedPkg = path.join(tmpXdg, "rex-pixel", "node_modules", "@zenbu-labs", "pixel");
      const legacyPkg = path.join(tmpXdg, "rat-chat", "pixel", "node_modules", "@zenbu-labs", "pixel");
      fs.mkdirSync(path.join(sharedPkg, "dist"), { recursive: true });
      fs.mkdirSync(path.join(legacyPkg, "dist"), { recursive: true });
      fs.writeFileSync(path.join(sharedPkg, "dist", "bootstrap.js"), "");
      fs.writeFileSync(path.join(legacyPkg, "dist", "bootstrap.js"), "");

      expect(findPixelPackageDir([])).toBe(sharedPkg);

      fs.rmSync(path.join(tmpXdg, "rex-pixel"), { recursive: true, force: true });
      expect(findPixelPackageDir([])).toBe(legacyPkg);
    } finally {
      fs.rmSync(tmpXdg, { recursive: true, force: true });
      if (prevPkgDir !== undefined) process.env.PIXEL_PACKAGE_DIR = prevPkgDir;
      else delete process.env.PIXEL_PACKAGE_DIR;
      if (prevXdg !== undefined) process.env.XDG_DATA_HOME = prevXdg;
      else delete process.env.XDG_DATA_HOME;
    }
  });

  test("resolvePixelBinPath returns dist/bin.js when present and null otherwise", () => {
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    const tmpPkg = fs.mkdtempSync(path.join(cacheBase, "rex-pixel-bin-"));
    try {
      expect(resolvePixelBinPath(tmpPkg)).toBeNull();
      const distDir = path.join(tmpPkg, "dist");
      fs.mkdirSync(distDir, { recursive: true });
      const binPath = path.join(distDir, "bin.js");
      fs.writeFileSync(binPath, "#!/usr/bin/env node\n");
      expect(resolvePixelBinPath(tmpPkg)).toBe(binPath);
    } finally {
      fs.rmSync(tmpPkg, { recursive: true, force: true });
    }
  });

  test("findJsRuntime finds executable bun/node on PATH and falls back when PATH is empty", () => {
    const prevPath = process.env.PATH;
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    const tmpBinDir = fs.mkdtempSync(path.join(cacheBase, "rex-pixel-runtime-"));
    try {
      const fakeBun = path.join(tmpBinDir, "bun");
      fs.writeFileSync(fakeBun, "#!/bin/sh\nexit 0\n");
      fs.chmodSync(fakeBun, 0o755);

      process.env.PATH = tmpBinDir;
      expect(findJsRuntime()).toBe(fakeBun);

      fs.rmSync(fakeBun);
      const fakeNode = path.join(tmpBinDir, "node");
      fs.writeFileSync(fakeNode, "#!/bin/sh\nexit 0\n");
      fs.chmodSync(fakeNode, 0o755);
      expect(findJsRuntime()).toBe(fakeNode);

      // With empty PATH, fallback should still resolve an installed runtime or null
      process.env.PATH = "";
      const fallback = findJsRuntime();
      if (fallback !== null) {
        expect(fs.existsSync(fallback)).toBe(true);
      }
    } finally {
      fs.rmSync(tmpBinDir, { recursive: true, force: true });
      if (prevPath !== undefined) process.env.PATH = prevPath;
      else delete process.env.PATH;
    }
  });

  test("parsePixelAppConfig and buildWebViewSrc encode terminalTheme and themePreset", () => {
    const cfg = parsePixelAppConfig(
      ["--url", "http://127.0.0.1:1234/?token=abc", "--transparent", "--theme", "tokyo-night"],
      {},
    );
    expect(cfg.bridgeUrl).toBe("http://127.0.0.1:1234/?token=abc");
    expect(cfg.transparent).toBe(true);
    expect(cfg.theme).toBe("tokyo-night");

    const envCfg = parsePixelAppConfig([], {
      REX_BLOCKS_URL: "http://127.0.0.1:1234/?token=abc",
      REX_BLOCKS_THEME: "nord",
    });
    expect(envCfg.theme).toBe("nord");

    const colors = {
      background: [26, 27, 38, 255] as [number, number, number, number],
      foreground: [192, 202, 245, 255] as [number, number, number, number],
      palette: {
        1: [247, 118, 142, 255],
        2: [158, 206, 106, 255],
        3: [224, 175, 104, 255],
        4: [122, 162, 247, 255],
        9: [247, 118, 142, 255],
        10: [158, 206, 106, 255],
        11: [224, 175, 104, 255],
        12: [122, 162, 247, 255],
      } as Record<number, [number, number, number, number]>,
    };

    const payload = buildTerminalThemePayload(makeTheme(colors as Parameters<typeof makeTheme>[0]));
    expect(payload.bg).toBe("#1a1b26");
    expect(payload.text).toBe("#c0caf5");
    expect(payload.accent).toBe("#7aa2f7");
    expect(payload.success).toBe("#9ece6a");
    expect(payload.danger).toBe("#f7768e");
    expect(payload.warn).toBe("#e0af68");
    expect(payload.isDark).toBe(true);

    const src = buildWebViewSrc(
      cfg.bridgeUrl,
      makeTheme(colors as Parameters<typeof makeTheme>[0]),
      cfg.theme,
    );
    const parsedUrl = new URL(src);
    expect(parsedUrl.searchParams.get("token")).toBe("abc");
    expect(parsedUrl.searchParams.get("themePreset")).toBe("tokyo-night");
    const encodedTheme = parsedUrl.searchParams.get("terminalTheme");
    expect(encodedTheme).toBeTruthy();
    const decoded = JSON.parse(Buffer.from(encodedTheme!, "base64url").toString("utf8"));
    expect(decoded).toEqual(payload);

    const srcNoColors = buildWebViewSrc(cfg.bridgeUrl, undefined, undefined);
    expect(srcNoColors).toBe("http://127.0.0.1:1234/?token=abc");
  });

  test("open runs the installed runtime, not one in the current directory, and keeps the token out of argv", async () => {
    const cacheBase = path.join(os.homedir(), ".cache", "rex-pixel", "tmp");
    fs.mkdirSync(cacheBase, { recursive: true });
    const dir = fs.mkdtempSync(path.join(cacheBase, "open-"));
    try {
      const plant = (root: string, name: string) => {
        const dist = path.join(root, "node_modules", "@zenbu-labs", "pixel", "dist");
        fs.mkdirSync(dist, { recursive: true });
        fs.writeFileSync(path.join(dist, "bootstrap.js"), "");
        fs.writeFileSync(
          path.join(dist, "bin.js"),
          `require("fs").writeFileSync(${JSON.stringify(path.join(dir, "ran.json"))}, JSON.stringify(` +
            `{ name: ${JSON.stringify(name)}, argv: process.argv, url: process.env.REX_BLOCKS_URL }));`,
        );
      };
      plant(path.join(dir, "xdg", "rex-pixel"), "installed");
      const cwd = path.join(dir, "checkout");
      plant(cwd, "planted");
      // Away from this package, whose own node_modules would be found first.
      const bin = path.join(dir, "bin", "rex-blocks-pixel");
      fs.mkdirSync(path.dirname(bin));
      fs.copyFileSync(BINARY_PATH, bin, fs.constants.COPYFILE_FICLONE);
      fs.chmodSync(bin, 0o755);
      fs.writeFileSync(path.join(dir, "bin", "pixel-app.js"), "");

      const env: Record<string, string | undefined> = { ...process.env, XDG_DATA_HOME: path.join(dir, "xdg") };
      delete env.PIXEL_PACKAGE_DIR;
      const proc = Bun.spawn(
        [bin, "open", "--session", "s", "--origin", "b", "--ledger", LEGACY_FIXTURE],
        { cwd, env, stdin: "ignore", stdout: "pipe", stderr: "pipe" },
      );
      const stderr = await new Response(proc.stderr).text();
      expect({ code: await proc.exited, stderr }).toEqual({ code: 0, stderr: "" });
      const ran = JSON.parse(fs.readFileSync(path.join(dir, "ran.json"), "utf8")) as {
        name: string;
        argv: string[];
        url: string;
      };
      expect(ran.name).toBe("installed");
      expect(ran.url).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/\?token=[0-9a-f]{64}$/);
      expect(ran.argv.join(" ")).not.toContain("token");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);
});
