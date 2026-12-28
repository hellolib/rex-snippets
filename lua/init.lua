-- rex-snippets: snippet manager plugin for Rex (Lua entry point).
--
-- Usage in ~/.config/rex/init.lua:
--   require("rex-snippets").setup{}
--
-- setup options:
--   key             shortcut to toggle the panel
--                   (default "cmd+option+i" on macOS, "ctrl+alt+i" elsewhere)
--   panel_layout    "sidecar" | "overlay" (default "overlay")
--   panel_ratio     sidecar width ratio when panel_layout = "sidecar" (default 0.30)
--   overlay_ratio   overlay width/height ratio (default 0.70)
--   language        "auto" | "zh-CN" | "en-US" (default "auto")
--   bin             path to the rex-snippets binary (default: $REX_SNIPPETS_BIN or
--                   ~/.local/bin/rex-snippets)

local M = {}

local active_opts = {}
local PANEL_LABEL = "rex-snippets"
local IS_WINDOWS = package.config:sub(1, 1) == "\\"
local PATH_SEP = IS_WINDOWS and "\\" or "/"
local MACOS = nil

local function run_capture(argv)
  local ok, h = pcall(rex.exec.start, argv)
  if not ok or not h then
    return nil
  end
  local wok, r = pcall(function()
    return h:wait()
  end)
  if not wok or type(r) ~= "table" then
    return nil
  end
  return r
end

local function trim(s)
  if type(s) ~= "string" then
    return ""
  end
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function is_macos()
  if MACOS == nil then
    MACOS = false
    if package.config:sub(1, 1) ~= "\\" then
      local r = run_capture({ "uname", "-s" })
      if r and type(r.stdout) == "string" then
        MACOS = trim(r.stdout) == "Darwin"
      end
    end
  end
  return MACOS
end

local function getenv(name)
  local ok, value = pcall(function()
    return os.getenv(name)
  end)
  if ok and type(value) == "string" and value ~= "" then
    return value
  end
  return nil
end

local function expand_home(path)
  if type(path) ~= "string" then
    return path
  end
  local home = getenv("HOME") or getenv("USERPROFILE") or ""
  if path == "~" then
    return home
  end
  if path:sub(1, 2) == "~/" or path:sub(1, 2) == "~\\" then
    return home .. path:sub(2)
  end
  return path
end

local function home_dir()
  local h = getenv("HOME") or getenv("USERPROFILE")
  if h then
    return h
  end
  if not IS_WINDOWS then
    local r = run_capture({ "sh", "-c", "printf %s \"$HOME\"" })
    if r and type(r.stdout) == "string" and r.stdout ~= "" then
      return trim(r.stdout)
    end
  end
  local drive = getenv("HOMEDRIVE")
  local hpath = getenv("HOMEPATH")
  if drive and hpath then
    return drive .. hpath
  end
  if IS_WINDOWS then
    local sysdrive = getenv("SystemDrive")
    return sysdrive and (sysdrive .. "\\Users\\Default") or "C:\\"
  end
  return "/tmp"
end

local function local_app_data()
  return getenv("LOCALAPPDATA") or (home_dir() .. PATH_SEP .. "AppData" .. PATH_SEP .. "Local")
end

local function app_data()
  return getenv("APPDATA") or (home_dir() .. PATH_SEP .. "AppData" .. PATH_SEP .. "Roaming")
end

local function current_uid()
  local uid = getenv("UID") or ""
  if uid == "" and not IS_WINDOWS then
    local r = run_capture({ "id", "-u" })
    if r and r.ok and type(r.stdout) == "string" then
      uid = trim(r.stdout)
    end
  end
  if uid == "" then
    uid = IS_WINDOWS and (getenv("USERNAME") or "0") or "0"
  end
  return uid
end

local function default_bin_path()
  if IS_WINDOWS then
    return local_app_data() .. PATH_SEP .. "Programs" .. PATH_SEP .. "rex-snippets" .. PATH_SEP .. "rex-snippets.exe"
  end
  return home_dir() .. PATH_SEP .. ".local" .. PATH_SEP .. "bin" .. PATH_SEP .. "rex-snippets"
end

local function default_code_dir()
  local rex_config = getenv("REX_CONFIG")
  if rex_config then
    if rex_config:lower():match("%.lua$") then
      return rex_config:gsub("[\\/][^\\/]+$", "") .. PATH_SEP .. "rex-snippets"
    end
    return rex_config .. PATH_SEP .. "rex-snippets"
  end
  if IS_WINDOWS then
    local cfg = getenv("XDG_CONFIG_HOME") or app_data()
    return cfg .. PATH_SEP .. "rex" .. PATH_SEP .. "rex-snippets"
  end
  local cfg = getenv("XDG_CONFIG_HOME") or (home_dir() .. "/.config")
  return cfg .. "/rex/rex-snippets"
end

local function data_dir()
  local override = getenv("REX_SNIPPETS_DATA_DIR")
  if override then
    return expand_home(override)
  end
  local xdg = getenv("XDG_DATA_HOME")
  if xdg then
    return expand_home(xdg) .. PATH_SEP .. "rex-snippets"
  end
  if IS_WINDOWS then
    return local_app_data() .. PATH_SEP .. "rex-snippets"
  end
  return home_dir() .. "/.local/share/rex-snippets"
end

local function runtime_dir()
  if IS_WINDOWS then
    return local_app_data() .. PATH_SEP .. "Temp" .. PATH_SEP .. "rex-snippets"
  end
  local xdg = getenv("XDG_RUNTIME_DIR")
  if xdg then
    return expand_home(xdg) .. "/rex-snippets"
  end
  -- macOS has no XDG_RUNTIME_DIR; $TMPDIR is already per-user, matching the
  -- Rust fallback (std::env::temp_dir()).
  local tmp = getenv("TMPDIR")
  if tmp then
    return (tmp:gsub("/+$", "")) .. "/rex-snippets-" .. current_uid()
  end
  return "/tmp/rex-snippets-" .. current_uid()
end

local function code_dir()
  local ok, info = pcall(function()
    return debug and debug.getinfo and debug.getinfo(1, "S") or nil
  end)
  local source = ok and info and info.source or ""
  local path = source:match("^@(.*)$") or source
  if path:find("[\\/]") then
    return path:match("^(.*)[\\/][^\\/]+$") or "."
  end
  if active_opts.code_dir then
    return active_opts.code_dir
  end
  return default_code_dir()
end

local function command_exists(name)
  if IS_WINDOWS then
    local r = run_capture({ "where", name })
    if r and r.ok and type(r.stdout) == "string" then
      return trim(r.stdout:match("[^\r\n]+") or "")
    end
    return nil
  end
  local r = run_capture({ "sh", "-c", "command -v " .. name .. " 2>/dev/null" })
  if r and type(r.stdout) == "string" and r.stdout ~= "" then
    return trim(r.stdout)
  end
  return nil
end

local function rex_bin()
  local override = active_opts.rex_bin or getenv("REX_BIN")
  if override and override ~= "" then
    return override
  end
  local found = command_exists(IS_WINDOWS and "rex.exe" or "rex")
  if found and found ~= "" then
    return found
  end
  local candidates
  if IS_WINDOWS then
    local local_app = local_app_data()
    local program_files = getenv("ProgramFiles") or "C:\\Program Files"
    local program_files_x86 = getenv("ProgramFiles(x86)")
    candidates = {
      local_app .. PATH_SEP .. "Superlogical" .. PATH_SEP .. "Rex" .. PATH_SEP .. "bin" .. PATH_SEP .. "rex.exe",
      local_app .. PATH_SEP .. "Programs" .. PATH_SEP .. "Rex" .. PATH_SEP .. "rex.exe",
      local_app .. PATH_SEP .. "Programs" .. PATH_SEP .. "Rex Server" .. PATH_SEP .. "rex.exe",
      program_files .. PATH_SEP .. "Rex" .. PATH_SEP .. "rex.exe",
      program_files .. PATH_SEP .. "Rex Server" .. PATH_SEP .. "rex.exe",
      home_dir() .. PATH_SEP .. ".local" .. PATH_SEP .. "bin" .. PATH_SEP .. "rex.exe",
      "C:\\Program Files\\Rex\\rex.exe",
      "C:\\Program Files\\Rex Server\\rex.exe",
    }
    if program_files_x86 and program_files_x86 ~= "" then
      candidates[#candidates + 1] =
        program_files_x86 .. PATH_SEP .. "Rex Server" .. PATH_SEP .. "rex.exe"
    end
  else
    candidates = {
      home_dir() .. "/.local/bin/rex",
      "/usr/local/bin/rex",
      "/opt/homebrew/bin/rex",
      "/usr/bin/rex",
      -- On macOS the server app is launched with a minimal PATH that may not
      -- include its bundled CLI; fall back to the app bundle like rex-ssh does.
      home_dir()
        .. "/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex",
    }
  end
  for _, candidate in ipairs(candidates) do
    local f = io.open(candidate, "r")
    if f then
      f:close()
      return candidate
    end
  end
  return IS_WINDOWS and "rex.exe" or "rex"
end

local function plugin_bin(opts)
  local candidate = opts and opts.bin
  if not candidate or candidate == "" then
    candidate = getenv("REX_SNIPPETS_BIN")
  end
  if not candidate or candidate == "" then
    return default_bin_path()
  end
  return expand_home(candidate)
end

local function read_json_file(path)
  local f = io.open(path, "r")
  if not f then
    return {}
  end
  local content = f:read("*a")
  f:close()
  if not content or content == "" then
    return {}
  end
  local ok, decoded = pcall(rex.json.decode, content)
  if ok and type(decoded) == "table" then
    return decoded
  end
  return {}
end

local function clamp_ratio(value, default)
  local ratio = tonumber(value) or default
  if ratio < 0.05 then
    ratio = 0.05
  end
  if ratio > 0.9 then
    ratio = 0.9
  end
  return ratio
end

local function settings_file_patch()
  local data = read_json_file(data_dir() .. "/settings.json")
  local patch = {}
  for _, field in ipairs({
    "panel_layout",
    "panel_ratio",
    "overlay_ratio",
    "language",
    "confirm_delete",
    "show_key_hints",
  }) do
    if data[field] ~= nil then
      patch[field] = data[field]
    end
  end
  return patch
end

local function setup_patch(opts)
  local patch = {}
  for _, field in ipairs({
    "panel_layout",
    "panel_ratio",
    "overlay_ratio",
    "language",
    "confirm_delete",
    "show_key_hints",
  }) do
    if opts[field] ~= nil then
      patch[field] = opts[field]
    end
  end
  return patch
end

local function effective_layout(opts)
  local file_patch = settings_file_patch()
  local layout = "overlay"
  local ratio = 0.30
  local overlay_ratio = 0.70
  if opts.panel_layout ~= nil then
    layout = opts.panel_layout
  end
  if file_patch.panel_layout ~= nil then
    layout = file_patch.panel_layout
  end
  if opts.panel_ratio ~= nil then
    ratio = clamp_ratio(opts.panel_ratio, 0.30)
  end
  if file_patch.panel_ratio ~= nil then
    ratio = clamp_ratio(file_patch.panel_ratio, 0.30)
  end
  if opts.overlay_ratio ~= nil then
    overlay_ratio = clamp_ratio(opts.overlay_ratio, 0.70)
  end
  if file_patch.overlay_ratio ~= nil then
    overlay_ratio = clamp_ratio(file_patch.overlay_ratio, 0.70)
  end
  if layout ~= "sidecar" and layout ~= "overlay" then
    layout = "overlay"
  end
  return layout, ratio, overlay_ratio
end

local function overlay_bounds(ratio)
  local off = (1 - ratio) / 2
  return { off, off, ratio, ratio }
end

local function server_endpoint()
  local status = rex.call("server.status", {})
  if type(status) ~= "table" or type(status.listeners) ~= "table" then
    return ""
  end
  local fallback
  local pipe_fallback
  local tcp_fallback
  for _, listener in ipairs(status.listeners) do
    local ep = listener.endpoint
    if type(ep) == "string" and ep:match("^unix://") then
      if listener.primary then
        return ep
      end
      fallback = fallback or ep
    elseif type(ep) == "string" and ep:match("^npipe://") then
      if listener.primary then
        return ep
      end
      pipe_fallback = pipe_fallback or ep
    elseif type(ep) == "string" and ep:match("^tcp://127%.0%.0%.1:") then
      if listener.primary then
        return ep
      end
      tcp_fallback = tcp_fallback or ep
    end
  end
  return fallback or pipe_fallback or tcp_fallback or ""
end

local function sanitize_name(s)
  return (tostring(s):gsub("[^%w]", "-"))
end

local function short_hash(text)
  local h = 5381
  for i = 1, #text do
    h = (h * 33 + text:byte(i)) % 4294967296
  end
  return string.format("%08x", h)
end

local function socket_path(session_id, window_id)
  local scope = sanitize_name(session_id)
  if window_id and window_id ~= "" then
    scope = scope .. "-" .. sanitize_name(window_id)
  end
  if IS_WINDOWS then
    return "\\\\.\\pipe\\rex-snippets-" .. sanitize_name(current_uid()) .. "-" .. scope
  end
  local dir = runtime_dir()
  local uid = sanitize_name(current_uid())
  local path = dir .. "/" .. uid .. "-" .. scope .. ".sock"
  -- sockaddr_un.sun_path is 104 bytes on macOS/BSD (108 on Linux); fall back
  -- to a short hashed scope when the readable name would not fit.
  if #path > 100 then
    path = dir .. "/" .. uid .. "-" .. short_hash(uid .. "-" .. scope) .. ".sock"
  end
  return path
end

local function find_panel(session_id, window_id)
  local view = rex.call("session.view", { session_id = session_id })
  if type(view) ~= "table" then
    return nil
  end
  for _, window in ipairs(view.windows or {}) do
    if not window_id or window_id == "" or window.window_id == window_id then
      for _, layer in ipairs(window.layers or {}) do
        for _, block in ipairs(layer.blocks or {}) do
          if block.label == PANEL_LABEL and block.creator_name == "com.superlogical.terminal" then
            return {
              block_id = block.block_id,
              layer_id = layer.layer_id,
              window_id = window.window_id,
              kind = layer.kind,
            }
          end
        end
      end
    end
  end
  return nil
end

local function session_has_windows(session_id)
  local view = rex.call("session.view", { session_id = session_id })
  return type(view) == "table" and type(view.windows) == "table" and #view.windows > 0
end

local function close_panel(session_id, panel)
  if not panel then
    return false
  end
  if panel.kind == "floating" and panel.layer_id then
    local ok = rex.call("session.close_layer", {
      session_id = session_id,
      layer_id = panel.layer_id,
    })
    return ok ~= nil
  end
  local ok = rex.call("block.close", {
    session_id = session_id,
    block_id = panel.block_id,
  })
  return ok ~= nil
end

local function panel_layout_node(opts, setup_json, sock)
  local bin = plugin_bin(opts)
  return rex.layout.block{
    flavor = "com.superlogical.terminal.shell",
    label = PANEL_LABEL,
    options = {
      cwd = home_dir(),
      command = { bin, "panel", "--socket", sock },
      env = {
        REX_SNIPPETS_SETUP = setup_json,
      },
    },
  }
end

local function probe_bridge(bin, sock)
  local r = run_capture({ bin, "probe-bridge", sock })
  return r ~= nil and r.ok == true
end

local function ensure_bridge(opts, ctx, session_id, window_id, sock, setup_json)
  local bin = plugin_bin(opts)
  if probe_bridge(bin, sock) then
    return true
  end
  local endpoint = server_endpoint()
  if endpoint == "" then
    rex.log("rex-snippets: no local server endpoint found")
    return false
  end
  local args = {
    sock = sock,
    session_id = session_id,
    window_id = window_id or "",
    client_id = tostring(ctx and ctx.client_id or ""),
    anchor_id = tostring(ctx and ctx.block_id or ""),
    panel_bin = bin,
    setup_json = setup_json,
    home = home_dir(),
    code_dir = code_dir(),
  }
  local argv = {
    rex_bin(),
    "-S", endpoint,
    "do",
    code_dir() .. PATH_SEP .. "bridge.lua",
    "--session", session_id,
    "--args", rex.json.encode(args),
  }
  local ok, started = pcall(function()
    return rex.exec.start(argv, { detach = true, cwd = home_dir() })
  end)
  if not ok or not started then
    rex.log("rex-snippets: failed to start bridge: " .. tostring(started))
    return false
  end
  return true
end

function M.open_panel(ctx, opts)
  opts = opts or active_opts or {}
  local session_id = ctx and ctx.session_id
  if not session_id or session_id == "" then
    rex.log("rex-snippets: no current session")
    return false
  end
  local window_id = ctx and ctx.window_id or ""
  local existing = find_panel(session_id, window_id)
  if existing then
    close_panel(session_id, existing)
    return true
  end
  local sock = socket_path(session_id, window_id)
  local setup_json = rex.json.encode(setup_patch(opts))
  if not ensure_bridge(opts, ctx, session_id, window_id, sock, setup_json) then
    return false
  end
  if find_panel(session_id, window_id) then
    return true
  end
  local layout_name, ratio, overlay_ratio = effective_layout(opts)
  local layout = panel_layout_node(opts, setup_json, sock)
  -- Rex 1.x rejects session.new_layer with 409 when the session is empty.
  if not session_has_windows(session_id) then
    rex.call("session.attach", { session_id = session_id })
    local created, err = rex.call("session.new_window", {
      session_id = session_id,
      window_label = "rex-snippets",
      layout = layout,
      focus = true,
    })
    if not created then
      rex.log("rex-snippets: failed to open panel in empty session: " .. tostring(err))
      return false
    end
    return true
  end
  local created, err
  if layout_name == "overlay" then
    created, err = rex.call("session.new_layer", {
      session_id = session_id,
      bounds = overlay_bounds(overlay_ratio),
      focus = true,
      layout = layout,
    })
    if not created then
      rex.call("session.attach", { session_id = session_id })
      created, err = rex.call("session.new_layer", {
        session_id = session_id,
        bounds = overlay_bounds(overlay_ratio),
        focus = true,
        layout = layout,
      })
    end
  else
    local params = {
      session_id = session_id,
      direction = "horizontal",
      side = "before",
      ratio = ratio,
      focus = true,
      layout = layout,
    }
    if ctx and ctx.block_id and ctx.block_id ~= "" then
      params.anchor_id = ctx.block_id
    end
    created, err = rex.call("session.new_split", params)
    if not created then
      rex.call("session.attach", { session_id = session_id })
      created, err = rex.call("session.new_split", params)
    end
  end
  if not created then
    rex.log("rex-snippets: failed to open panel: " .. tostring(err))
    return false
  end
  return true
end

function M.setup(opts)
  opts = opts or {}
  active_opts = opts
  local key = opts.key
  if key == nil then
    key = is_macos() and "cmd+option+i" or "ctrl+alt+i"
  end
  rex.action{
    name = "rex_snippets_open",
    title = "Snippets: Open Manager",
    description = "Open the rex-snippets snippet manager panel",
    category = "rex-snippets",
    keywords = "snippet, snippets, command, manager, rex-snippets",
    run = function(ctx)
      return M.open_panel(ctx, active_opts)
    end,
  }
  if key ~= false and key ~= "" then
    rex.bind(key, "rex_snippets_open")
  end
  return M
end

return M
