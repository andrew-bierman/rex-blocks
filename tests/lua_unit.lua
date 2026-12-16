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
if _G.rex ~= nil then
  local lines = list(root .. "/fixtures/ledger.jsonl", O)
  local items, cmds = M.pick_items(lines, 100)
  eq(#items, 7, "origin items (junk, malformed and other-pane lines dropped)")
  eq(items[1].title, "echo done", "newest first")
  eq(cmds[items[1].id], "echo done", "id maps to cmd")
  eq(#M.pick_items(list(root .. "/fixtures/ledger.jsonl", O, { "--failed" }), 100), 3, "failed filter")
  eq(#M.pick_items(list(root .. "/fixtures/ledger.jsonl", O, { "--agent" }), 100), 2, "agent filter")
  eq(#M.pick_items(lines, 2), 2, "limit")
  eq(#M.pick_items(lines, nil), 7, "nil limit keeps all items")

  -- The rex-ledger hook's real shape (daily files in a directory) reaches the picker too.
  local hook = M.pick_items(list(root .. "/fixtures/hook-ledger", O), 100)
  eq(#hook, 6, "hook-shape fixture directory yields items")
end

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

-- Edge cases: empty ledger string, spaces & quotes in ledger path.
local empty_ledger_argv = M.argv({ binary = "b", ledger = "" }, "S", "B")
eq(table.concat(empty_ledger_argv, " "), "b --session S --origin B", "empty ledger omitted from argv")
local empty_list_argv = M.list_argv({ binary = "b", pick_limit = 5 }, "S", "B", { ledger = "" })
eq(table.concat(empty_list_argv, " "), "b --list --json --session S --origin B --limit 5", "empty ledger omitted from list_argv")
local weird_ledger = "/tmp/my 'dir' & \"quotes\"/ledger.jsonl"
local weird_argv = M.argv({ binary = "b", ledger = weird_ledger }, "S", "B")
eq(weird_argv[7], weird_ledger, "spaces and quotes preserved as single argv element")

-- ~/.bun/bin resolution fallback
eq(M.resolve_binary("rex-blocks-pixel", {
  home = "/u/home",
  path = "/usr/bin:/bin",
  amber_prefix = "",
  xdg_data_home = "",
  exists = function(p) return p == "/u/home/.bun/bin/rex-blocks-pixel" end,
}), "/u/home/.bun/bin/rex-blocks-pixel", "resolve ~/.bun/bin/rex-blocks-pixel")

-- pixel_argv and option validation
local pargv = M.pixel_argv({ bin = "/u/bin/rex-blocks-pixel", ledger = "/l.jsonl", transparent = true }, "S", "B")
eq(table.concat(pargv, " "), "/u/bin/rex-blocks-pixel open --session S --origin B --ledger /l.jsonl --transparent", "pixel_argv with ledger and transparent")
local pargv_opaque = M.pixel_argv({ transparent = false }, "S", "B")
eq(table.concat(pargv_opaque, " "), "rex-blocks-pixel open --session S --origin B", "pixel_argv defaults without transparent")

eq(M.validate_opts({ renderer = "tui", transparent = true }).renderer, "tui", "validate tui")
eq(M.validate_opts({ renderer = "pixel", transparent = false }).renderer, "pixel", "validate pixel")
eq(M.validate_opts({ renderer = "auto", transparent = true }).renderer, "auto", "validate auto")
local bad_r = pcall(M.validate_opts, { renderer = "bogus", transparent = true })
eq(bad_r, false, "reject invalid renderer")
local bad_t = pcall(M.validate_opts, { renderer = "tui", transparent = "yes" })
eq(bad_t, false, "reject non-boolean transparent")
local bad_b = pcall(M.validate_opts, { renderer = "pixel", transparent = true, bin = "" })
eq(bad_b, false, "reject empty bin")

-- blocks_open renderer dispatch ("tui", "pixel", "auto") with mocked rex
local saved_rex = _G.rex
local actions = {}
local exec_calls = {}
local split_calls = {}
local pixel_probe_ok = true
_G.rex = {
  action = function(spec) actions[spec.name] = spec end,
  bind = function() end,
  layout = { block = function(t) return t end },
  session = {
    new_split = function(t)
      split_calls[#split_calls + 1] = t
      return { block_ids = { "block:split-1" } }, nil
    end,
  },
  exec = function(argv)
    exec_calls[#exec_calls + 1] = argv
    if argv[1] == "rex-blocks-pixel" and argv[2] == "--version" then
      return pixel_probe_ok and { ok = true, stdout = "0.1.0" } or { ok = false, stderr = "not found" }
    end
    return { ok = true, stdout = "0.2.2" }
  end,
}

M.setup({ renderer = "tui" })
local res_tui = actions.blocks_open.run({ block_id = "B", session_id = "S" }, {})
eq(res_tui.block_id, "block:split-1", "tui mode opens split")
eq(#split_calls, 1, "tui mode calls new_split")

exec_calls = {}
split_calls = {}
pixel_probe_ok = true
local res_pixel = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "pixel" })
eq(res_pixel.renderer, "pixel", "pixel mode returns pixel renderer")
eq(res_pixel.block_id, "block:split-1", "pixel mode opens split")
eq(#split_calls, 1, "pixel mode calls new_split")
eq(#exec_calls, 1, "pixel mode only probes version via exec")
eq(split_calls[1].layout.options.command[1]:match("[^/]+$"), "rex-blocks-pixel", "pixel mode launches rex-blocks-pixel in split")
eq(split_calls[1].layout.options.command[2], "open", "pixel mode passes open subcommand")

exec_calls = {}
split_calls = {}
pixel_probe_ok = true
local res_auto_ok = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "auto" })
eq(res_auto_ok.renderer, "pixel", "auto mode uses pixel when probe succeeds")
eq(res_auto_ok.block_id, "block:split-1", "auto mode opens split for pixel")
eq(#split_calls, 1, "auto mode calls new_split")
eq(#exec_calls, 1, "auto mode only probes version via exec")

exec_calls = {}
split_calls = {}
pixel_probe_ok = false
local res_auto_fb = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "auto" })
eq(res_auto_fb.block_id, "block:split-1", "auto mode falls back to tui when pixel probe fails")

_G.rex = saved_rex
return "ok"
