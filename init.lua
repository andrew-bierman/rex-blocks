-- rex-blocks entrypoint.
--
-- Config use (see README):
--   package.path = "/path/to/rex-blocks/lua/?.lua;" .. package.path
--   require("rex_blocks").setup{ binary = "/path/to/rex-blocks", ledger = "~/.local/share/rex-ledger/ledger.jsonl" }
--
-- Script use (testing): `rex do /path/to/init.lua --action blocks_open -s S -b B`
-- registers the actions with defaults. [lua-ref] rex.args exists only in scripts.
--
-- [config] "Splitting Configuration": require resolves names beside the running
-- file, so "lua.rex_blocks" finds lua/rex_blocks.lua next to this file.
local M = require("lua.rex_blocks")
-- A script's return value is printed as JSON, so it must not return the module.
if rex.args ~= nil then
  M.setup{}
  return
end
return M
