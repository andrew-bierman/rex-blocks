-- rex-blocks entrypoint.
--
-- Config use (see README):
--   package.path = "/path/to/rex-blocks/lua/?.lua;" .. package.path
--   require("rex_blocks").setup{ binary = "/path/to/rex-blocks", ledger = "~/.local/share/rex-ledger/ledger.jsonl" }
--
-- Script use (testing): `rex do /path/to/init.lua --action blocks_open -s S -b B`
-- registers the actions with defaults. [lua-ref] rex.args exists only in scripts.
local src = debug and debug.getinfo and debug.getinfo(1, "S").source or ""
local dir = src:match("^@(.*)[/\\]init%.lua$")
if dir then package.path = dir .. "/lua/?.lua;" .. package.path end

local M = require("rex_blocks")
if rex.args ~= nil then M.setup{} end
return M
