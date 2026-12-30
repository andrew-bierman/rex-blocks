# rex-blocks

Warp-style command blocks for [Rex](https://www.superlogical.com/rex/docs/). Open a split next to any pane and browse what ran there, one block per command: the command, directory, exit code, duration and output. Re-run a block in the original pane or copy its output.

Rex plugins cannot draw into Rex's own panes, so the view is a small terminal UI in its own split. It reads command history from [rex-ledger](https://github.com/andrew-bierman/rex-ledger).

## Install

Linux, Rex `1.0.1+`, Git and [rustup](https://rustup.rs) or [mise](https://mise.jdx.dev). `rust-toolchain.toml` pins Rust 1.96.1, so rustup selects it without a default toolchain. Install [rex-ledger](https://github.com/andrew-bierman/rex-ledger) first and turn on its shell hook.

Install with [Amber](https://github.com/rawnly/amber) (recommended):

Add the plugin spec to `~/.config/rex/init.lua` (`main = "rex_blocks"` is required):

```lua
local amber = dofile(os.getenv("HOME") .. "/.local/share/rex/amber/amber.lua")

amber.setup({
  plugins = {
    {
      "andrew-bierman/rex-blocks",
      main = "rex_blocks",
      -- version = "^0.4.0",
      build = 'cargo build --release --locked && mkdir -p "$AMBER_PREFIX/bin" && cp "${CARGO_TARGET_DIR:-target}/release/rex-blocks" "$AMBER_PREFIX/bin/rex-blocks"',
      opts = {
        ledger = "~/.local/share/rex-ledger",
        bind   = "ctrl+b>B",   -- optional
      },
    },
  },
})
```

If you installed Amber with Homebrew, replace the `dofile` path with the path printed by `brew info amber-rex` (for example `/opt/homebrew/opt/amber-rex/libexec/amber.lua`). If your `init.lua` already loads `amber` earlier, omit the `local amber = ...` line.

Then reload Rex so Amber sees the declared plugin, install it, and verify the config:

```sh
rex config reload
amber install andrew-bierman/rex-blocks
rex config check
```

<details>
<summary>Alternative: install.sh or manual install</summary>

```sh
curl -fsSL https://raw.githubusercontent.com/andrew-bierman/rex-blocks/main/install.sh | bash
```

Or clone to `~/.config/rex/plugins/rex-blocks`, run `PREFIX="$HOME/.local" mise run install` (without `PREFIX` it builds into `.dev/bin`, for development), and load `lua/rex_blocks.lua` in `~/.config/rex/init.lua`.

</details>

## Try it

1. Run a few commands in a pane while `rex-ledger` records.
2. Open the palette and run **Blocks: Open for This Pane** (or press `ctrl+b>B`).
3. `j`/`k` to move, `Enter` to expand, `y` to copy output, `r` to re-run in the origin pane, `q` to quit.

## Docs

- Keys, flags, and configuration: [docs/REFERENCE.md](docs/REFERENCE.md)
- Known limits and untested areas: [docs/LIMITATIONS.md](docs/LIMITATIONS.md)
- Design notes: [docs/DESIGN.md](docs/DESIGN.md)
- Verification and tests: [CONTRIBUTING.md](CONTRIBUTING.md)

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
