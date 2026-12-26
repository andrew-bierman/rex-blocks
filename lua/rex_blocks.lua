-- rex-blocks: Lua side. Deliberately tiny; the TUI lives in the Rust sidecar.
--
-- Registers two actions:
--   blocks_open  open the sidecar in a split next to a pane
--   blocks_pick  palette-only fallback, opens no split (still runs the binary for --list)
--
-- Docs cited next to each rex.* call. Pages (all under https://www.superlogical.com/rex/docs/):
--   [actions]  customize/actions.md       (rex.action, args, ctx, rex.ui.pick)
--   [config]   customize/config.md        (require, load-time vs later)
--   [lua-ref]  reference/lua.md           (rex.* function reference)
--   [scripts]  automate/lua-scripts.md    (rex.session.new_split, rex.json)
--   [api]      reference/api.md           (block.method)
-- Limits [actions]: a custom action times out at 30s, a key-bound function at 5s.
-- Both actions here finish in well under a second.

local M = {}

-- [actions] "Defining an Action": flavor for a shell block. [lua-ref] rex.layout.block.
local SHELL = "com.superlogical.terminal.shell"

local defaults = {
  binary = "rex-blocks",   -- sidecar executable (absolute path recommended)
  bin = nil,               -- optional PixelGUI binary override (defaults to "rex-blocks-pixel")
  renderer = "tui",        -- "tui" | "pixel" | "auto"
  placement = "auto",      -- "auto" | "panel" | "split"
  panel_bounds = { 0.12, 0.08, 0.76, 0.84 }, -- floating layer bounds { x, y, w, h }
  transparent = true,      -- pass --transparent to PixelGUI
  theme = nil,             -- optional PixelGUI theme preset (e.g. "auto", "tokyo-night")
  ledger = nil,            -- ledger dir or JSONL file; nil = sidecar default
  direction = "horizontal",
  side = "after",
  ratio = 0.5,
  capture_format = nil,    -- "text" | "vt" | "html" (sidecar --capture-format)
  wl_copy = false,         -- sidecar --wl-copy
  bind = nil,              -- optional key for blocks_open, e.g. "ctrl+b>B"
  pick_limit = 500,        -- most recent commands shown by blocks_pick
}

local function merge(base, over)
  local out = {}
  for k, v in pairs(base) do out[k] = v end
  for k, v in pairs(over or {}) do out[k] = v end
  return out
end

local function expand_home(path, home)
  if path == nil then return nil end
  home = home or os.getenv("HOME")
  if home and path:sub(1, 2) == "~/" then return home .. path:sub(2) end
  return path
end

local function default_exists(path)
  local f = io.open(path, "rb")
  if f then
    -- A directory opens fine but cannot be read; keep looking past it.
    local first = f:read(1)
    f:close()
    return first ~= nil
  end
  return false
end

-- An optional string argument. "" (`ledger=$UNSET`) is truthy in Lua but means not given.
local function given(v)
  if v ~= "" then return v end
end

-- Why a rex.exec call failed. A timeout or a silent exit leaves stderr empty.
local function why(r, err)
  if r == nil then return tostring(err) end
  if r.timed_out then return "timed out" end
  if type(r.stderr) == "string" and r.stderr:match("%S") then return r.stderr end
  return "exit " .. tostring(r.code)
end

-- Shorten display text to at most `max` bytes without splitting a UTF-8 character.
local function clip(text, max)
  if #text <= max then return text end
  local cut = max
  while cut > 0 do
    local b = text:byte(cut + 1)
    if b < 0x80 or b >= 0xC0 then break end
    cut = cut - 1
  end
  return text:sub(1, cut) .. "…"
end

-- Resolve a bare binary name (e.g. "rex-blocks") under minimal launchd/systemd
-- PATH (/usr/bin:/bin). Checks PATH first, then standard user/package bin dirs.
function M.resolve_binary(bin, env)
  if type(bin) ~= "string" or bin == "" then return bin end
  env = env or {}
  local home = env.home
  if home == nil then home = os.getenv("HOME") end
  local expanded = expand_home(bin, home)
  if expanded:find("/", 1, true) then return expanded end

  local exists = env.exists or default_exists
  local path_env = env.path
  if path_env == nil then path_env = os.getenv("PATH") or "" end
  for dir in path_env:gmatch("[^:]+") do
    local candidate = dir:gsub("/+$", "") .. "/" .. expanded
    if exists(candidate) then return candidate end
  end

  local amber_prefix = env.amber_prefix
  if amber_prefix == nil then amber_prefix = os.getenv("AMBER_PREFIX") end
  local xdg_data_home = env.xdg_data_home
  if xdg_data_home == nil then xdg_data_home = os.getenv("XDG_DATA_HOME") end

  local fallbacks = {}
  local function add_prefix(p)
    if type(p) == "string" and p ~= "" then
      local clean = expand_home(p, home):gsub("/+$", "")
      fallbacks[#fallbacks + 1] = clean .. "/bin/" .. expanded
    end
  end

  add_prefix(env.prefix)
  add_prefix(amber_prefix)
  if type(xdg_data_home) == "string" and xdg_data_home ~= "" then
    local clean_xdg = expand_home(xdg_data_home, home):gsub("/+$", "")
    fallbacks[#fallbacks + 1] = clean_xdg .. "/rex/plugins/.amber/bin/" .. expanded
  end
  if home and home ~= "" then
    local clean_home = home:gsub("/+$", "")
    fallbacks[#fallbacks + 1] = clean_home .. "/.local/share/rex/plugins/.amber/bin/" .. expanded
    fallbacks[#fallbacks + 1] = clean_home .. "/.local/bin/" .. expanded
    fallbacks[#fallbacks + 1] = clean_home .. "/.bun/bin/" .. expanded
    fallbacks[#fallbacks + 1] = clean_home .. "/.cargo/bin/" .. expanded
  end
  fallbacks[#fallbacks + 1] = "/opt/homebrew/bin/" .. expanded
  fallbacks[#fallbacks + 1] = "/usr/local/bin/" .. expanded
  for _, candidate in ipairs(fallbacks) do
    if exists(candidate) then return candidate end
  end
  return expanded
end

-- Argv for the sidecar. Pure, unit-tested via `rex do -e`.
function M.argv(opts, session, origin)
  local argv = { opts.binary, "--session", session, "--origin", origin }
  if opts.ledger and opts.ledger ~= "" then
    argv[#argv + 1] = "--ledger"
    argv[#argv + 1] = expand_home(opts.ledger)
  end
  if opts.capture_format then
    argv[#argv + 1] = "--capture-format"
    argv[#argv + 1] = opts.capture_format
  end
  if opts.wl_copy then argv[#argv + 1] = "--wl-copy" end
  return argv
end

-- Argv for the PixelGUI host (`rex-blocks-pixel open ...`). Pure.
function M.pixel_argv(opts, session, origin)
  local pixel_bin = opts.bin or "rex-blocks-pixel"
  local argv = { pixel_bin, "open", "--session", session, "--origin", origin }
  if opts.ledger and opts.ledger ~= "" then
    argv[#argv + 1] = "--ledger"
    argv[#argv + 1] = expand_home(opts.ledger)
  end
  if opts.transparent then
    argv[#argv + 1] = "--transparent"
  end
  if opts.theme and opts.theme ~= "" then
    argv[#argv + 1] = "--theme"
    argv[#argv + 1] = opts.theme
  end
  return argv
end

function M.validate_opts(opts)
  if opts.renderer ~= "tui" and opts.renderer ~= "pixel" and opts.renderer ~= "auto" then
    error("rex_blocks: invalid renderer '" .. tostring(opts.renderer) .. "' (expected 'tui', 'pixel', or 'auto')", 0)
  end
  if opts.placement ~= nil and opts.placement ~= "auto" and opts.placement ~= "panel" and opts.placement ~= "split" then
    error("rex_blocks: invalid placement '" .. tostring(opts.placement) .. "' (expected 'auto', 'panel', or 'split')", 0)
  end
  if opts.panel_bounds ~= nil then
    if type(opts.panel_bounds) ~= "table" or #opts.panel_bounds ~= 4 then
      error("rex_blocks: panel_bounds must be a 4-element table { x, y, w, h }", 0)
    end
    for i = 1, 4 do
      if type(opts.panel_bounds[i]) ~= "number" then
        error("rex_blocks: panel_bounds[" .. i .. "] must be a number", 0)
      end
    end
    local x, y, w, h = opts.panel_bounds[1], opts.panel_bounds[2], opts.panel_bounds[3], opts.panel_bounds[4]
    if w <= 0 or h <= 0 then
      error("rex_blocks: panel_bounds width and height must be positive", 0)
    end
    -- Fractions of the window; the slack absorbs float rounding such as 0.7 + 0.3.
    if x < 0 or y < 0 or x + w > 1 + 1e-9 or y + h > 1 + 1e-9 then
      error("rex_blocks: panel_bounds must fit inside the window (fractions from 0 to 1)", 0)
    end
  end
  if opts.binary ~= nil and (type(opts.binary) ~= "string" or opts.binary == "") then
    error("rex_blocks: binary must be a non-empty string", 0)
  end
  -- Rex only checks these when the split opens, so catch them at config load.
  if opts.direction ~= nil and opts.direction ~= "horizontal" and opts.direction ~= "vertical" then
    error("rex_blocks: invalid direction '" .. tostring(opts.direction) .. "' (expected 'horizontal' or 'vertical')", 0)
  end
  if opts.side ~= nil and opts.side ~= "before" and opts.side ~= "after" then
    error("rex_blocks: invalid side '" .. tostring(opts.side) .. "' (expected 'before' or 'after')", 0)
  end
  if opts.ratio ~= nil and (type(opts.ratio) ~= "number" or opts.ratio <= 0 or opts.ratio >= 1) then
    error("rex_blocks: ratio must be a number between 0 and 1", 0)
  end
  if type(opts.transparent) ~= "boolean" then
    error("rex_blocks: transparent must be a boolean", 0)
  end
  if opts.bin ~= nil and (type(opts.bin) ~= "string" or opts.bin == "") then
    error("rex_blocks: bin must be a non-empty string or nil", 0)
  end
  if opts.theme ~= nil and type(opts.theme) ~= "string" then
    error("rex_blocks: theme must be a string or nil", 0)
  end
  -- These reach the sidecar's argv; a bad value would otherwise fail inside the
  -- new split (or, for a truthy non-boolean wl_copy, silently turn it on).
  local cf = opts.capture_format
  if cf ~= nil and cf ~= "text" and cf ~= "vt" and cf ~= "html" then
    error("rex_blocks: invalid capture_format '" .. tostring(cf) .. "' (expected 'text', 'vt', or 'html')", 0)
  end
  if opts.wl_copy ~= nil and type(opts.wl_copy) ~= "boolean" then
    error("rex_blocks: wl_copy must be a boolean", 0)
  end
  local pl = opts.pick_limit
  -- rex.ui.pick refuses a prompt with more than 2000 items.
  if pl ~= nil and (type(pl) ~= "number" or pl < 1 or pl > 2000 or pl ~= math.floor(pl)) then
    error("rex_blocks: pick_limit must be a whole number from 1 to 2000", 0)
  end
  if opts.ledger ~= nil and type(opts.ledger) ~= "string" then
    error("rex_blocks: ledger must be a string or nil", 0)
  end
  return opts
end

function M.resolve_placement(opts, use_pixel)
  if opts.placement == "panel" or (opts.placement == "auto" and use_pixel) then
    return "panel"
  end
  return "split"
end

-- Build pick items from `rex-blocks --list --json` output lines (oldest first;
-- shown newest first). The sidecar binary does all ledger parsing and
-- filtering (schema, junk, control characters), so there is exactly one
-- definition of what a ledger entry is. Pure; never calls rex.ui.
-- Rex also refuses a prompt over 512 KiB of JSON, so long text is shortened for display
-- (the full command is still what gets typed) and the oldest rows that do not fit are left out.
-- Returns items, commands (id -> command text).
local PICK_TEXT, PICK_BYTES = 300, 480 * 1024
function M.pick_items(lines, limit)
  local items, cmds, used = {}, {}, 0
  for i = #lines, 1, -1 do
    if limit and #items >= limit then break end
    -- [scripts] rex.json.decode reads JSON; pcall because a stray line must not abort the picker.
    local ok, e = pcall(rex.json.decode, lines[i])
    if ok and type(e) == "table" and type(e.cmd) == "string" then
      local id = tostring(#items + 1)
      local sub = type(e.cwd) == "string" and e.cwd or ""
      if type(e.snippet_line) == "string" then sub = sub .. "  |  " .. e.snippet_line end
      local item = {
        id = id,
        title = clip(e.cmd, PICK_TEXT),
        subtitle = clip(sub, PICK_TEXT),
        -- [actions] "Asking for a Choice": icon must be one of the listed names.
        icon = "terminal",
        detail = (type(e.exit) ~= "number") and "" or (e.exit == 0 and "ok" or ("exit " .. tostring(e.exit))),
      }
      used = used + #rex.json.encode(item) + 1
      if used > PICK_BYTES then break end
      items[#items + 1] = item
      cmds[id] = e.cmd
    end
  end
  return items, cmds
end

-- Argv for `rex-blocks --list --json`. Pure.
function M.list_argv(opts, session, origin, args)
  -- %d: a float such as 500.0 would print as "500.0", which --limit rejects.
  local argv = { opts.binary, "--list", "--json", "--session", session, "--origin", origin,
    "--limit", string.format("%d", opts.pick_limit) }
  local ledger = expand_home(given(args.ledger) or opts.ledger)
  if ledger and ledger ~= "" then argv[#argv + 1] = "--ledger"; argv[#argv + 1] = ledger end
  if args.failed then argv[#argv + 1] = "--failed" end
  if args.agent then argv[#argv + 1] = "--agent" end
  return argv
end

-- Argv for `rex-blocks --type-command`. Pure.
function M.type_argv(opts, session, origin, cmd)
  -- One `--type-command=CMD` element: as a separate element, a recorded command
  -- that starts with a hyphen would be parsed as another option.
  return { opts.binary, "--type-command=" .. cmd, "--session", session, "--origin", origin }
end

-- Why a pick returned nothing: only "cancelled" is the user's own doing.
-- [lua-ref] rex.ui.pick returns nil plus a reason (timeout, no_client, unsupported, failed).
function M.pick_failed(reason)
  return reason ~= nil and reason ~= "cancelled"
end

-- Find the pane an action is for: its full ID, and the session and window that hold it.
-- `block=ID` can name a pane in another session, or a short ID or label from this one, so
-- the caller's session is only right for the action's own block. Errors if no pane matches.
function M.resolve_origin(ctx, args, action)
  local origin = args.block or ctx.block_id
  if origin == nil then error(action .. ": no origin block; pass block=ID", 0) end
  -- Rex resolves an empty name to the focused pane, so `block=$UNSET` would act on that one.
  if origin == "" then error(action .. ": block is empty; pass block=ID", 0) end
  -- A full block ID scopes the search to the session that holds it; other names are
  -- looked up in the caller's session. [api] target.resolve
  -- Only a full ID may be the scope: Rex would read a label there as a session's label.
  local scopes = { origin:match("^block:") and origin or nil, ctx.session_id }
  local answered, reason = false, nil
  for i = 1, 2 do
    if scopes[i] ~= nil then
      local ok, res = pcall(rex.call, "target.resolve",
        { queries = { origin }, kinds = { "block" }, scope = { session = scopes[i] } })
      local r = ok and type(res) == "table" and type(res.results) == "table" and res.results[1]
      if r then
        if r.status == "resolved" then return r.target.block_id, r.target.session_id, r.target.window_id end
        answered, reason = true, r.reason or r.status
      end
    end
  end
  if answered then error(action .. ": no pane matches block " .. origin .. ": " .. tostring(reason), 0) end
  -- A Rex without target.resolve: the caller's session is the best guess.
  if ctx.session_id == nil then error(action .. ": no session in ctx", 0) end
  return origin, ctx.session_id, nil
end

function M.setup(user, plugin)
  local opts = M.validate_opts(merge(defaults, user))
  local prefix = type(plugin) == "table" and (plugin.prefix or plugin.plugin_dir) or nil
  opts.binary = M.resolve_binary(opts.binary, { prefix = prefix })
  if opts.bin ~= nil then
    opts.bin = M.resolve_binary(opts.bin, { prefix = prefix })
  end

  -- [actions] name: lowercase letters, digits, underscores. args: a trailing ? marks optional.
  -- [lua-ref] rex.action{...}
  rex.action{
    name = "blocks_open",
    title = "Blocks: Open for This Pane",
    description = "Open the rex-blocks sidecar in a split next to this pane.",
    category = "Blocks",
    keywords = "blocks warp commands history ledger",
    args = { block = "string?", binary = "string?", bin = "string?", renderer = "string?", placement = "string?", theme = "string?", ledger = "string?", focus = "boolean?" },
    run = function(ctx, args)
      -- [actions] ctx.block_id is the action's block, ctx.session_id its session.
      local origin, session, window = M.resolve_origin(ctx, args, "blocks_open")
      -- Rex refuses layout changes outside the action's own session.
      if ctx.session_id ~= nil and session ~= ctx.session_id then
        error("blocks_open: block " .. origin .. " is in another session; run it there with -s " .. session, 0)
      end
      local o = M.validate_opts(merge(opts, {
        renderer = args.renderer or opts.renderer,
        placement = args.placement or opts.placement,
        bin = args.bin or opts.bin,
        theme = args.theme or opts.theme,
        ledger = given(args.ledger) or opts.ledger,
      }))
      local use_pixel = false
      local pixel_bin = M.resolve_binary(o.bin or "rex-blocks-pixel", { prefix = prefix })
      if o.renderer == "pixel" then
        local probe, perr = rex.exec({ pixel_bin, "--version" }, { timeout = 3 })
        if probe == nil or not probe.ok then
          error("blocks_open: pixel binary not usable at " .. tostring(pixel_bin) .. ": " ..
            why(probe, perr), 0)
        end
        o.bin = pixel_bin
        use_pixel = true
      elseif o.renderer == "auto" then
        local probe = rex.exec({ pixel_bin, "--version" }, { timeout = 3 })
        if probe ~= nil and probe.ok then
          o.bin = pixel_bin
          use_pixel = true
        end
      end

      if not use_pixel then
        o.binary = M.resolve_binary(args.binary or opts.binary, { prefix = prefix })
        local probe, perr = rex.exec({ o.binary, "--version" }, { timeout = 3 })
        if probe == nil or not probe.ok then
          error("blocks_open: binary not usable at " .. tostring(o.binary) .. ": " ..
            why(probe, perr), 0)
        end
      end

      local cmd = use_pixel and M.pixel_argv(o, session, origin) or M.argv(o, session, origin)
      local layout = rex.layout.block{
        flavor = SHELL,
        options = { command = cmd },
      }
      local placement = M.resolve_placement(o, use_pixel)
      local target, err
      if placement == "panel" then
        target, err = rex.session.new_layer{
          session_id = session,
          window_id = window, -- without it the layer lands in the active window
          bounds = o.panel_bounds,
          focus = args.focus ~= false,
          layout = layout,
        }
      else
        -- [scripts] rex.session.new_split{...} with a rex.layout.block command; [lua-ref] same.
        target, err = rex.session.new_split{
          session_id = session,
          anchor_id = origin,
          direction = o.direction,
          side = o.side,
          ratio = o.ratio,
          focus = args.focus ~= false,
          layout = layout,
        }
      end
      if err ~= nil then error(err, 0) end
      local res = { block_id = target.block_ids[1], origin = origin, placement = placement }
      if use_pixel then res.renderer = "pixel" end
      return res
    end,
  }

  rex.action{
    name = "blocks_pick",
    title = "Blocks: Pick a Command",
    description = "Palette-only list of this pane's recent commands; the choice is typed at the prompt without Enter. Opens no split.",
    category = "Blocks",
    keywords = "blocks warp commands history ledger",
    args = { block = "string?", ledger = "string?", failed = "boolean?", agent = "boolean?" },
    run = function(ctx, args)
      local origin, session = M.resolve_origin(ctx, args, "blocks_pick")
      local o = merge(opts, {})
      o.binary = M.resolve_binary(opts.binary, { prefix = prefix })
      -- [scripts] rex.exec runs a program with no shell and returns { ok, code, stdout, stderr }.
      local r, xerr = rex.exec(M.list_argv(o, session, origin, args), { timeout = 10 })
      if r == nil then error("blocks_pick: cannot run " .. tostring(o.binary) .. ": " .. why(r, xerr), 0) end
      if not r.ok then error("blocks_pick: " .. tostring(o.binary) .. " failed: " .. why(r), 0) end
      local lines = {}
      for line in r.stdout:gmatch("[^\n]+") do lines[#lines + 1] = line end
      local items, cmds = M.pick_items(lines, opts.pick_limit)
      if #items == 0 then
        -- [lua-ref] rex.log(level, message)
        rex.log("info", "blocks_pick: no recorded commands for " .. origin)
        return { count = 0 }
      end
      -- [actions] rex.ui.pick shows a list in the palette and returns the item id, or nil
      -- plus a reason; prompts only work inside an action (UNTESTED: needs a connected Rex app).
      local id, reason = rex.ui.pick{ title = "Blocks", placeholder = "Filter commands", items = items }
      if id == nil then
        if M.pick_failed(reason) then
          rex.log("warn", "blocks_pick: prompt did not complete: " .. tostring(reason))
        end
        return { cancelled = true, reason = reason }
      end
      -- Typing goes through `rex-blocks --type-command`, which refuses when a program
      -- is running, clears the line, and reads it back before leaving it unexecuted.
      local t, terr = rex.exec(M.type_argv(o, session, origin, cmds[id]), { timeout = 10 })
      if t == nil then error("blocks_pick: cannot run " .. tostring(o.binary) .. ": " .. tostring(terr), 0) end
      if not t.ok then error("blocks_pick: " .. why(t), 0) end
      return { typed = cmds[id] }
    end,
  }

  -- [lua-ref] rex.bind(key, action[, args]) works at config load only.
  if opts.bind then rex.bind(opts.bind, "blocks_open") end
  return M
end

return M
