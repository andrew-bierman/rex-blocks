import { expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";

// Reads the output of `bun run build`, which CI runs before the tests.
test("the built bundle carries production React", () => {
  const dist = path.resolve(import.meta.dir, "../dist");
  const scripts = fs.readdirSync(dist).filter((name) => name.endsWith(".js"));
  expect(scripts.length).toBeGreaterThan(0);
  for (const name of scripts) {
    expect(fs.readFileSync(path.join(dist, name), "utf8")).not.toContain("jsxDEV");
  }
});
