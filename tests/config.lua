-- Sample user config, also used by `rex config check tests/config.lua`.
-- [config] "Splitting Configuration": require loads Lua files.
package.path = (os.getenv("REX_BLOCKS_DIR") or ".") .. "/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = "rex-blocks",
  ledger = "~/.local/share/rex-ledger/ledger.jsonl",
  bind = "ctrl+b>B",
}
