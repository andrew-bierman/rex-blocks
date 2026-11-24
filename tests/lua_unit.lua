-- Pure-function checks for the Lua module. Run:
--   REX_BLOCKS_DIR=$PWD rex do tests/lua_unit.lua
-- Touches no session and shows no UI.
package.path = (os.getenv("REX_BLOCKS_DIR") or ".") .. "/lua/?.lua;" .. package.path
local M = require("rex_blocks")

local function eq(a, b, msg)
  if a ~= b then error(msg .. ": expected " .. tostring(b) .. ", got " .. tostring(a), 0) end
end

local f = io.open((os.getenv("REX_BLOCKS_DIR") or ".") .. "/fixtures/ledger.jsonl", "rb")
local lines = {}
for l in f:lines() do lines[#lines + 1] = l end
f:close()

local O = "block:01-origin"
local items, cmds = M.pick_items(lines, O, 100)
eq(#items, 7, "origin items (junk, malformed and other-pane lines dropped)")
eq(items[1].title, "echo done", "newest first")
eq(cmds[items[1].id], "echo done", "id maps to cmd")

local failed = M.pick_items(lines, O, 100, { failed = true })
eq(#failed, 3, "failed filter")
local agent = M.pick_items(lines, O, 100, { agent = true })
eq(#agent, 2, "agent filter")
eq(#M.pick_items(lines, O, 2), 2, "limit")

local unsafe = M.pick_items({ '{"ts":1,"cmd":"a\\nb","rex_block":"x"}' }, "x", 10)
eq(#unsafe, 0, "commands with control characters are never offered")

local argv = M.argv({ binary = "/b/rex-blocks", ledger = "/l.jsonl", capture_format = "vt", wl_copy = true }, "S", "B")
eq(table.concat(argv, " "), "/b/rex-blocks --session S --origin B --ledger /l.jsonl --capture-format vt --wl-copy", "argv")
return "ok"
