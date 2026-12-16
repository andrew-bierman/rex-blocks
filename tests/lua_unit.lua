-- Pure-function checks for the Lua module. Run:
--   REX_BLOCKS_DIR=$PWD rex do tests/lua_unit.lua
-- Touches no session and shows no UI.
package.path = (os.getenv("REX_BLOCKS_DIR") or ".") .. "/lua/?.lua;" .. package.path
local M = require("rex_blocks")

local function eq(a, b, msg)
  if a ~= b then error(msg .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 0) end
end

-- pick_items consumes `rex-blocks --list --json` output, so the Lua side shares the
-- Rust adapter's definition of an entry. Feed it the real binary's output for the
-- same fixtures the Rust tests use (REX_BLOCKS_BIN, default target/debug/rex-blocks).
local root = os.getenv("REX_BLOCKS_DIR") or "."
local bin = os.getenv("REX_BLOCKS_BIN") or (root .. "/target/debug/rex-blocks")
local function list(ledger, origin, extra)
  local argv = { bin, "--list", "--json", "--session", "session:01", "--origin", origin, "--ledger", ledger }
  for _, a in ipairs(extra or {}) do argv[#argv + 1] = a end
  local r, err = rex.exec(argv)
  if r == nil then error("cannot run " .. bin .. ": " .. tostring(err), 0) end
  if not r.ok then error(bin .. ": " .. r.stderr, 0) end
  local lines = {}
  for l in r.stdout:gmatch("[^\n]+") do lines[#lines + 1] = l end
  return lines
end

local O = "block:01-origin"
local lines = list(root .. "/fixtures/ledger.jsonl", O)
local items, cmds = M.pick_items(lines, 100)
eq(#items, 7, "origin items (junk, malformed and other-pane lines dropped)")
eq(items[1].title, "echo done", "newest first")
eq(cmds[items[1].id], "echo done", "id maps to cmd")
eq(#M.pick_items(list(root .. "/fixtures/ledger.jsonl", O, { "--failed" }), 100), 3, "failed filter")
eq(#M.pick_items(list(root .. "/fixtures/ledger.jsonl", O, { "--agent" }), 100), 2, "agent filter")
eq(#M.pick_items(lines, 2), 2, "limit")

-- The rex-ledger hook's real shape (daily files in a directory) reaches the picker too.
local hook = M.pick_items(list(root .. "/fixtures/hook-ledger", O), 100)
eq(#hook, 6, "hook-shape fixture directory yields items")

eq(M.pick_failed("cancelled"), false, "cancel is quiet")
eq(M.pick_failed("no_client"), true, "no_client is reported")
eq(M.pick_failed(nil), false, "no reason is quiet")
local la = M.list_argv({ binary = "b", pick_limit = 5 }, "S", "B", { failed = true, ledger = "/l" })
eq(table.concat(la, " "), "b --list --json --session S --origin B --limit 5 --ledger /l --failed", "list argv")
eq(table.concat(M.type_argv({ binary = "b" }, "S", "B", "ls -l"), "|"), "b|--type-command|ls -l|--session|S|--origin|B", "type argv")

local argv = M.argv({ binary = "/b/rex-blocks", ledger = "/l.jsonl", capture_format = "vt", wl_copy = true }, "S", "B")
eq(table.concat(argv, " "), "/b/rex-blocks --session S --origin B --ledger /l.jsonl --capture-format vt --wl-copy", "argv")

-- Minimal-PATH binary resolution: bare name falls back to Amber and standard bin dirs.
local resolved = M.resolve_binary("rex-blocks", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  amber_prefix = "",
  xdg_data_home = "",
  exists = function(p) return p == "/u/home/.local/bin/rex-blocks" end,
})
eq(resolved, "/u/home/.local/bin/rex-blocks", "resolve bare binary under minimal PATH")
eq(M.resolve_binary("rex-blocks", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  amber_prefix = "/u/amber",
  xdg_data_home = "",
  exists = function(p) return p == "/u/amber/bin/rex-blocks" end,
}), "/u/amber/bin/rex-blocks", "resolve $AMBER_PREFIX/bin/rex-blocks")
eq(M.resolve_binary("rex-blocks", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  amber_prefix = "",
  xdg_data_home = "",
  exists = function(p) return p == "/u/home/.local/share/rex/plugins/.amber/bin/rex-blocks" end,
}), "/u/home/.local/share/rex/plugins/.amber/bin/rex-blocks", "resolve ~/.local/share/rex/plugins/.amber/bin/rex-blocks")
eq(M.resolve_binary("rex-blocks", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  amber_prefix = "",
  xdg_data_home = "/u/xdg",
  exists = function(p) return p == "/u/xdg/rex/plugins/.amber/bin/rex-blocks" end,
}), "/u/xdg/rex/plugins/.amber/bin/rex-blocks", "resolve $XDG_DATA_HOME/rex/plugins/.amber/bin/rex-blocks")
eq(M.resolve_binary("rex-blocks", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  prefix = "/u/ctx/",
  amber_prefix = "/u/amber/",
  exists = function(p)
    return p == "/u/ctx/bin/rex-blocks" or p == "/u/amber/bin/rex-blocks"
  end,
}), "/u/ctx/bin/rex-blocks", "ctx.prefix takes precedence over AMBER_PREFIX and strips trailing slash")
eq(M.resolve_binary("~/.local/bin/rex-blocks", { home = "/u/home" }), "/u/home/.local/bin/rex-blocks", "expand tilde binary")
eq(M.resolve_binary("/opt/bin/rex-blocks", { home = "/u/home" }), "/opt/bin/rex-blocks", "keep absolute binary")

-- Edge cases: nil limit, empty ledger string, spaces & quotes in ledger path.
eq(#M.pick_items(lines, nil), 7, "nil limit keeps all items")
local empty_ledger_argv = M.argv({ binary = "b", ledger = "" }, "S", "B")
eq(table.concat(empty_ledger_argv, " "), "b --session S --origin B", "empty ledger omitted from argv")
local empty_list_argv = M.list_argv({ binary = "b", pick_limit = 5 }, "S", "B", { ledger = "" })
eq(table.concat(empty_list_argv, " "), "b --list --json --session S --origin B --limit 5", "empty ledger omitted from list_argv")
local weird_ledger = "/tmp/my 'dir' & \"quotes\"/ledger.jsonl"
local weird_argv = M.argv({ binary = "b", ledger = weird_ledger }, "S", "B")
eq(weird_argv[7], weird_ledger, "spaces and quotes preserved as single argv element")
return "ok"
