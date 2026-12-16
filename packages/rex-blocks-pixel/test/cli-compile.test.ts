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
    const openArgs = parseCliArgs(["open", "--session", "S", "--origin", "B", "--transparent"]);
    expect(openArgs.command).toBe("open");
    expect(openArgs.transparent).toBe(true);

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
});
