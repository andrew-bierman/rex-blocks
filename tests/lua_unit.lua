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

  -- Rex refuses a prompt over 512 KiB, so long rows are shortened and the oldest left out.
  local long = {}
  for i = 1, 2000 do
    long[i] = rex.json.encode({ cmd = i .. (" é"):rep(400), cwd = "/w", snippet_line = ("x"):rep(16000), exit = 0 })
  end
  local fit, full = M.pick_items(long, 2000)
  eq(#rex.json.encode(fit) < 512 * 1024, true, "long rows stay under Rex's prompt size limit")
  eq(#fit > 500, true, "and most of them are still listed")
  eq(full[fit[1].id], "2000" .. (" é"):rep(400), "the newest is listed first and typed in full")
  eq(fit[1].title:match("^2000[ é]+…$") ~= nil, true, "a shortened title ends on a whole character")

  -- A directory named like the binary, earlier on PATH, is not the binary.
  local dir, name = bin:match("^(.*)/([^/]+)$")
  eq(M.resolve_binary(name, { path = root .. "/target:" .. dir, home = "" }), dir .. "/" .. name, "found on PATH")
  eq(M.resolve_binary("src", { path = root, home = "/nonexistent", amber_prefix = "", xdg_data_home = "" }), "src",
    "a directory is not a binary")
end

eq(M.pick_failed("cancelled"), false, "cancel is quiet")
eq(M.pick_failed("no_client"), true, "no_client is reported")
eq(M.pick_failed(nil), false, "no reason is quiet")
local la = M.list_argv({ binary = "b", pick_limit = 5 }, "S", "B", { failed = true, ledger = "/l" })
eq(table.concat(la, " "), "b --list --json --session S --origin B --limit 5 --ledger /l --failed", "list argv")
eq(table.concat(M.type_argv({ binary = "b" }, "S", "B", "ls -l"), "|"), "b|--type-command=ls -l|--session|S|--origin|B", "type argv")
eq(M.type_argv({ binary = "b" }, "S", "B", "-la")[2], "--type-command=-la", "hyphen command stays one argv element")
eq(M.list_argv({ binary = "b", pick_limit = 5.0 }, "S", "B", {})[9], "5", "float pick_limit prints as an integer")
do
  local base = { renderer = "tui", transparent = false }
  local function rejects(extra, what)
    local o = {}
    for k, v in pairs(base) do o[k] = v end
    for k, v in pairs(extra) do o[k] = v end
    eq(pcall(M.validate_opts, o), false, what)
  end
  eq(pcall(M.validate_opts, base), true, "minimal opts are valid")
  eq(pcall(M.validate_opts, { renderer = "tui", transparent = false, capture_format = "vt",
    wl_copy = true, pick_limit = 500, ledger = "~/l" }), true, "good sidecar opts are valid")
  rejects({ capture_format = "ansi" }, "unknown capture_format rejected")
  rejects({ wl_copy = "false" }, "string wl_copy rejected")
  rejects({ pick_limit = 0 }, "zero pick_limit rejected")
  rejects({ pick_limit = 2.5 }, "fractional pick_limit rejected")
  rejects({ pick_limit = "5" }, "string pick_limit rejected")
  rejects({ pick_limit = 2001 }, "pick_limit over Rex's 2000-item prompt cap rejected")
  rejects({ pick_limit = math.huge }, "infinite pick_limit rejected")
  rejects({ binary = "" }, "empty binary rejected")
  rejects({ binary = 5 }, "numeric binary rejected")
  rejects({ direction = "diagonal" }, "unknown direction rejected")
  rejects({ side = "left" }, "unknown side rejected")
  rejects({ ratio = "0.3" }, "string ratio rejected")
  rejects({ ratio = 2 }, "ratio over 1 rejected")
  rejects({ panel_bounds = { 0.5, 0.1, 0.6, 0.5 } }, "panel_bounds wider than the window rejected")
  eq(pcall(M.validate_opts, { renderer = "tui", transparent = false, pick_limit = 2000, binary = "b",
    direction = "vertical", side = "before", ratio = 0.3, panel_bounds = { 0.7, 0, 0.3, 1 } }), true, "good layout opts are valid")
  rejects({ ledger = 123 }, "numeric ledger rejected")
end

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
-- `ledger=$UNSET` must not replace the configured ledger with the sidecar's default.
local configured = M.list_argv({ binary = "b", pick_limit = 5, ledger = "/l" }, "S", "B", { ledger = "" })
eq(configured[#configured], "/l", "empty ledger arg keeps the configured ledger")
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
local pargv_theme = M.pixel_argv({ bin = "/u/bin/rex-blocks-pixel", transparent = false, theme = "tokyo-night" }, "S", "B")
eq(table.concat(pargv_theme, " "), "/u/bin/rex-blocks-pixel open --session S --origin B --theme tokyo-night", "pixel_argv forwards non-empty theme")
local pargv_empty_theme = M.pixel_argv({ transparent = false, theme = "" }, "S", "B")
eq(table.concat(pargv_empty_theme, " "), "rex-blocks-pixel open --session S --origin B", "pixel_argv omits empty theme")
local pargv_opaque = M.pixel_argv({ transparent = false }, "S", "B")
eq(table.concat(pargv_opaque, " "), "rex-blocks-pixel open --session S --origin B", "pixel_argv defaults without transparent")

eq(M.validate_opts({ renderer = "tui", transparent = true }).renderer, "tui", "validate tui")
eq(M.validate_opts({ renderer = "pixel", transparent = false }).renderer, "pixel", "validate pixel")
eq(M.validate_opts({ renderer = "auto", transparent = true }).renderer, "auto", "validate auto")
eq(M.validate_opts({ renderer = "pixel", transparent = true, theme = "nord" }).theme, "nord", "validate string theme")
eq(M.validate_opts({ renderer = "pixel", transparent = true, theme = nil }).theme, nil, "validate nil theme")
local bad_r = pcall(M.validate_opts, { renderer = "bogus", transparent = true })
eq(bad_r, false, "reject invalid renderer")
local bad_t = pcall(M.validate_opts, { renderer = "tui", transparent = "yes" })
eq(bad_t, false, "reject non-boolean transparent")
local bad_b = pcall(M.validate_opts, { renderer = "pixel", transparent = true, bin = "" })
eq(bad_b, false, "reject empty bin")
local bad_theme_num = pcall(M.validate_opts, { renderer = "pixel", transparent = true, theme = 123 })
eq(bad_theme_num, false, "reject numeric theme")
local bad_theme_bool = pcall(M.validate_opts, { renderer = "pixel", transparent = true, theme = true })
eq(bad_theme_bool, false, "reject boolean theme")

-- placement and panel_bounds validation + resolve_placement
eq(M.validate_opts({ renderer = "tui", transparent = true, placement = "auto" }).placement, "auto", "validate placement auto")
eq(M.validate_opts({ renderer = "tui", transparent = true, placement = "panel" }).placement, "panel", "validate placement panel")
eq(M.validate_opts({ renderer = "tui", transparent = true, placement = "split" }).placement, "split", "validate placement split")
eq(pcall(M.validate_opts, { renderer = "tui", transparent = true, placement = "float" }), false, "reject invalid placement")
eq(M.validate_opts({ renderer = "tui", transparent = true, panel_bounds = { 0.1, 0.1, 0.8, 0.8 } }).panel_bounds[3], 0.8, "validate panel_bounds")
eq(pcall(M.validate_opts, { renderer = "tui", transparent = true, panel_bounds = { 0.1, 0.1, 0.8 } }), false, "reject 3-element panel_bounds")
eq(pcall(M.validate_opts, { renderer = "tui", transparent = true, panel_bounds = { 0.1, 0.1, "0.8", 0.8 } }), false, "reject non-number panel_bounds")
eq(pcall(M.validate_opts, { renderer = "tui", transparent = true, panel_bounds = { 0.1, 0.1, 0, 0.8 } }), false, "reject non-positive panel_bounds width")

eq(M.resolve_placement({ placement = "auto" }, true), "panel", "resolve_placement auto+pixel -> panel")
eq(M.resolve_placement({ placement = "auto" }, false), "split", "resolve_placement auto+tui -> split")
eq(M.resolve_placement({ placement = "panel" }, false), "panel", "resolve_placement panel+tui -> panel")
eq(M.resolve_placement({ placement = "panel" }, true), "panel", "resolve_placement panel+pixel -> panel")
eq(M.resolve_placement({ placement = "split" }, true), "split", "resolve_placement split+pixel -> split")
eq(M.resolve_placement({ placement = "split" }, false), "split", "resolve_placement split+tui -> split")

-- blocks_open renderer & placement dispatch with mocked rex
local saved_rex = _G.rex
local actions = {}
local exec_calls = {}
local split_calls = {}
local layer_calls = {}
local pixel_probe_ok = true
local resolve_reply = function() error("unknown method") end -- as on a Rex without target.resolve
_G.rex = {
  action = function(spec) actions[spec.name] = spec end,
  call = function(method, params)
    eq(method, "target.resolve", "only target.resolve is called")
    return resolve_reply(params)
  end,
  bind = function() end,
  layout = { block = function(t) return t end },
  session = {
    new_split = function(t)
      split_calls[#split_calls + 1] = t
      return { block_ids = { "block:split-1" } }, nil
    end,
    new_layer = function(t)
      layer_calls[#layer_calls + 1] = t
      return { block_ids = { "block:layer-1" } }, nil
    end,
  },
  exec = function(cmd)
    exec_calls[#exec_calls + 1] = cmd
    if cmd[1]:match("[^/]+$") == "rex-blocks-pixel" and cmd[2] == "--version" then
      return pixel_probe_ok and { ok = true, stdout = "0.1.0" } or { ok = false, stderr = "not found" }
    end
    return { ok = true, stdout = "0.2.2" }
  end,
}

M.setup({ renderer = "tui" })
local res_tui = actions.blocks_open.run({ block_id = "B", session_id = "S" }, {})
eq(res_tui.block_id, "block:split-1", "tui mode with auto placement opens split")
eq(res_tui.placement, "split", "tui mode reports split placement")
eq(#split_calls, 1, "tui mode calls new_split")
eq(#layer_calls, 0, "tui mode does not call new_layer")

split_calls = {}
layer_calls = {}
local res_tui_panel = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { placement = "panel" })
eq(res_tui_panel.block_id, "block:layer-1", "tui mode with panel placement opens layer")
eq(res_tui_panel.placement, "panel", "tui mode with panel placement reports panel")
eq(#layer_calls, 1, "tui mode with panel placement calls new_layer")
eq(#split_calls, 0, "tui mode with panel placement does not call new_split")
eq(layer_calls[1].session_id, "S", "new_layer receives session_id")
eq(layer_calls[1].bounds[1], 0.12, "new_layer receives default panel_bounds")
eq(layer_calls[1].layout.options.command[1]:match("[^/]+$"), "rex-blocks", "tui panel launches rex-blocks")

exec_calls = {}
split_calls = {}
layer_calls = {}
pixel_probe_ok = true
local res_pixel = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "pixel" })
eq(res_pixel.renderer, "pixel", "pixel mode returns pixel renderer")
eq(res_pixel.block_id, "block:layer-1", "pixel mode with auto placement opens layer")
eq(res_pixel.placement, "panel", "pixel mode with auto placement reports panel")
eq(#layer_calls, 1, "pixel mode with auto placement calls new_layer")
eq(#split_calls, 0, "pixel mode with auto placement does not call new_split")
eq(#exec_calls, 1, "pixel mode only probes version via exec")
eq(layer_calls[1].layout.options.command[1]:match("[^/]+$"), "rex-blocks-pixel", "pixel mode launches rex-blocks-pixel in layer")
eq(layer_calls[1].layout.options.command[2], "open", "pixel mode passes open subcommand")

exec_calls = {}
split_calls = {}
layer_calls = {}
pixel_probe_ok = true
local res_pixel_split = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "pixel", placement = "split" })
eq(res_pixel_split.renderer, "pixel", "pixel+split returns pixel renderer")
eq(res_pixel_split.block_id, "block:split-1", "pixel+split opens split")
eq(res_pixel_split.placement, "split", "pixel+split reports split placement")
eq(#split_calls, 1, "pixel+split calls new_split")
eq(#layer_calls, 0, "pixel+split does not call new_layer")

exec_calls = {}
split_calls = {}
layer_calls = {}
pixel_probe_ok = true
local res_auto_ok = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "auto" })
eq(res_auto_ok.renderer, "pixel", "auto mode uses pixel when probe succeeds")
eq(res_auto_ok.block_id, "block:layer-1", "auto mode opens layer for pixel")
eq(res_auto_ok.placement, "panel", "auto mode reports panel for pixel")
eq(#layer_calls, 1, "auto mode calls new_layer when pixel succeeds")
eq(#split_calls, 0, "auto mode does not call new_split when pixel succeeds")
eq(#exec_calls, 1, "auto mode only probes version via exec")

exec_calls = {}
split_calls = {}
layer_calls = {}
pixel_probe_ok = false
local res_auto_fb = actions.blocks_open.run({ block_id = "B", session_id = "S" }, { renderer = "auto" })
eq(res_auto_fb.block_id, "block:split-1", "auto mode falls back to tui split when pixel probe fails")
eq(res_auto_fb.placement, "split", "auto mode fallback reports split placement")
eq(#split_calls, 1, "auto mode fallback calls new_split")
eq(#layer_calls, 0, "auto mode fallback does not call new_layer")

-- block=ID can be a short ID, for a pane in a window that is not the active one.
layer_calls = {}
resolve_reply = function(p)
  if p.scope.session ~= "S" then return { results = { { status = "not_found" } } } end
  return { results = { { status = "resolved", target = { block_id = "block:full", session_id = "S", window_id = "W2" } } } }
end
actions.blocks_open.run({ block_id = "B", session_id = "S" }, { block = "short", placement = "panel" })
eq(layer_calls[1].session_id, "S", "panel opens in the pane's session")
eq(layer_calls[1].window_id, "W2", "panel opens in the pane's window")
eq(table.concat(layer_calls[1].layout.options.command, " "):match("%-%-session.*"), "--session S --origin block:full", "argv names the resolved pane")

layer_calls, split_calls = {}, {}
resolve_reply = function() return { results = { { status = "not_found", reason = "gone" } } } end
local open_ok, open_err = pcall(actions.blocks_open.run, { block_id = "B", session_id = "S" }, { block = "nope" })
eq(open_ok, false, "unknown block is an error")
eq(open_err, "blocks_open: no pane matches block nope: gone", "unknown block error names it")
eq(#split_calls, 0, "unknown block opens nothing")

-- Rex resolves an empty name to the focused pane, so it must not be asked.
resolve_reply = function()
  return { results = { { status = "resolved", target = { block_id = "block:focused", session_id = "S", window_id = "W" } } } }
end
for _, action in ipairs({ "blocks_open", "blocks_pick" }) do
  local empty_ok, empty_err = pcall(actions[action].run, { block_id = "B", session_id = "S" }, { block = "" })
  eq(empty_ok, false, action .. " refuses an empty block")
  eq(empty_err, action .. ": block is empty; pass block=ID", action .. " says the block is empty")
end
eq(#split_calls, 0, "an empty block opens nothing")

resolve_reply = function()
  return { results = { { status = "resolved", target = { block_id = "block:far", session_id = "S2", window_id = "W" } } } }
end
local far_ok, far_err = pcall(actions.blocks_open.run, { block_id = "B", session_id = "S" }, { block = "block:far" })
eq(far_ok, false, "a pane in another session is an error")
eq(far_err, "blocks_open: block block:far is in another session; run it there with -s S2", "and says how to open it")
eq(#split_calls, 0, "and opens nothing")

_G.rex = saved_rex
return "ok"
