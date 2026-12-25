-- rex-snippets bridge: runs inside `rex do` (detached by lua/init.lua) and
-- relays insert/run requests from the panel to the focused terminal.

local A = rex.args or {}

local function arg(name, default)
  local v = A[name]
  if v == nil or v == "" then
    return default
  end
  return v
end

local sock = arg("sock", "")
local session_id = arg("session_id", "")
local window_id = arg("window_id", "")
local panel_bin = arg("panel_bin", "")
local home = arg("home", (os.getenv("TEMP") or os.getenv("TMP") or os.getenv("TMPDIR") or "/tmp"))
local anchor_id = arg("anchor_id", "")
local setup_json = arg("setup_json", "{}")
local panel_block_id = ""
local pending_close = nil
local IS_WINDOWS = package.config:sub(1, 1) == "\\"
  or (os.getenv("OS") or ""):lower():find("windows", 1, true) ~= nil
local closing = false
local seen_panel = false
local startup_ticks = 0
local stdout_buf = ""
local helper = nil

local actions = {}

local function log(msg)
  pcall(rex.log, "rex-snippets bridge: " .. tostring(msg))
end

local function pid_file_path()
  if IS_WINDOWS and sock:sub(1, 9) == "\\\\.\\pipe\\" then
    local name = sock:sub(10):gsub("[^%w%-_]", "_")
    local tmp = os.getenv("TEMP") or os.getenv("TMP") or "."
    return tmp .. "\\rex-snippets-" .. name .. ".pid"
  end
  return sock .. ".pid"
end

local function trim(s)
  if type(s) ~= "string" then
    return ""
  end
  return (s:gsub("^%s+", ""):gsub("%s+$", ""))
end

local function read_file(path)
  local f = io.open(path, "r")
  if not f then
    return nil
  end
  local content = f:read("*a")
  f:close()
  return content
end

local function get_view()
  local view = rex.call("session.view", { session_id = session_id })
  if type(view) == "table" then
    return view
  end
  return nil
end

local function find_window(view, window_id)
  if not view or not window_id or window_id == "" then
    return nil
  end
  for _, w in ipairs(view.windows or {}) do
    if w.window_id == window_id then
      return w
    end
  end
  return nil
end

local function find_panel(view)
  if not view then
    return nil
  end
  for _, w in ipairs(view.windows or {}) do
    for _, layer in ipairs(w.layers or {}) do
      for _, b in ipairs(layer.blocks or {}) do
        if b.label == "rex-snippets" and b.creator_name == "com.superlogical.terminal" then
          panel_block_id = b.block_id
          return {
            block_id = b.block_id,
            layer_id = layer.layer_id,
            window_id = w.window_id,
            kind = layer.kind,
            window = w,
          }
        end
      end
    end
  end
  return nil
end

local function close_panel_info(info)
  if not info then
    return true
  end
  if info.kind == "floating" and info.layer_id then
    local ok = rex.call("session.close_layer", {
      session_id = session_id,
      layer_id = info.layer_id,
    })
    return ok ~= nil
  end
  local ok = rex.call("block.close", {
    session_id = session_id,
    block_id = info.block_id,
  })
  return ok ~= nil
end

local function is_terminal_block(b, panel_id)
  return b.block_id ~= panel_id and b.creator_name == "com.superlogical.terminal"
end

-- Pick the terminal the snippet should go to: the block that was focused when
-- the panel opened if it still exists, otherwise the most recent focused
-- non-panel terminal.
local function pick_terminal(view, panel)
  local panel_id = panel and panel.block_id or panel_block_id
  if anchor_id ~= "" and anchor_id ~= panel_id then
    for _, w in ipairs(view.windows or {}) do
      for _, layer in ipairs(w.layers or {}) do
        for _, b in ipairs(layer.blocks or {}) do
          if b.block_id == anchor_id and b.creator_name == "com.superlogical.terminal" then
            return b, w
          end
        end
      end
    end
  end
  local panel_window = panel and panel.window_id or window_id
  -- Prefer the panel's own window, non-panel block.
  for _, w in ipairs(view.windows or {}) do
    if w.window_id == panel_window then
      for _, layer in ipairs(w.layers or {}) do
        for _, b in ipairs(layer.blocks or {}) do
          if is_terminal_block(b, panel_id) then
            return b, w
          end
        end
      end
    end
  end
  for _, w in ipairs(view.windows or {}) do
    for _, layer in ipairs(w.layers or {}) do
      for _, b in ipairs(layer.blocks or {}) do
        if is_terminal_block(b, panel_id) then
          return b, w
        end
      end
    end
  end
  return nil, nil
end

local function send_to_terminal(command, submit)
  if type(command) ~= "string" or command == "" then
    return nil, "err.command_required", {}
  end
  local view = get_view()
  if not view then
    return nil, "err.session_not_found", {}
  end
  local panel = find_panel(view)
  local block, window = pick_terminal(view, panel)
  if not block then
    return nil, "err.no_terminal", {}
  end
  -- Focus the target terminal so the input lands in the right place.
  if panel then
    rex.call("session.focus_block", {
      session_id = session_id,
      block_id = block.block_id,
    })
  end
  local parts
  if submit then
    parts = { { paste = command }, { key = "enter" } }
  else
    parts = { { paste = command } }
  end
  local ok, err = rex.call("block.method", {
    session_id = session_id,
    block_id = block.block_id,
    method = "input",
    args = { parts = parts },
  })
  if ok == nil then
    return nil, "err.input_failed", { error = tostring(err or "") }
  end
  if panel and pending_close == nil then
    -- Close the panel layer after the panel itself has had a chance to exit.
    pending_close = { info = panel, ticks = 2 }
  end
  return {
    block_id = block.block_id,
    window_id = window and window.window_id or "",
    submitted = submit and true or false,
  }
end


local function panel_layout_node(setup)
  return rex.layout.block{
    flavor = "com.superlogical.terminal.shell",
    label = "rex-snippets",
    options = {
      cwd = home,
      command = { panel_bin, "panel", "--socket", sock },
      env = { REX_SNIPPETS_SETUP = setup },
    },
  }
end

function actions.switch_layout(params)
  local layout = params.layout or "overlay"
  if layout ~= "sidecar" and layout ~= "overlay" then
    return nil, "err.invalid_layout", { layout = tostring(layout) }
  end
  local function clamp(v, default)
    v = tonumber(v) or default
    if v < 0.05 then v = 0.05 end
    if v > 0.90 then v = 0.90 end
    return v
  end
  local ratio = clamp(params.ratio, 0.30)
  local overlay_ratio = clamp(params.overlay_ratio, 0.70)

  local view = get_view()
  local old = find_panel(view)
  local old_id = old and old.block_id or nil
  local anchor_id = nil
  if old then
    -- Choose an anchor block in the old panel's window (excluding the panel).
    local w = old.window or find_window(view, old.window_id)
    if w then
      if w.focused_block_id and w.focused_block_id ~= old_id then
        anchor_id = w.focused_block_id
      end
      if not anchor_id then
        for _, layer in ipairs(w.layers or {}) do
          for _, b in ipairs(layer.blocks or {}) do
            if b.block_id ~= old_id then
              anchor_id = b.block_id
              break
            end
          end
          if anchor_id then
            break
          end
        end
      end
    end
  end

  local new_layout = panel_layout_node(setup_json)
  local created, err
  if layout == "overlay" then
    local off = (1 - overlay_ratio) / 2
    created, err = rex.call("session.new_layer", {
      session_id = session_id,
      bounds = { off, off, overlay_ratio, overlay_ratio },
      focus = true,
      layout = new_layout,
    })
    if not created then
      rex.call("session.attach", { session_id = session_id })
      created, err = rex.call("session.new_layer", {
        session_id = session_id,
        bounds = { off, off, overlay_ratio, overlay_ratio },
        focus = true,
        layout = new_layout,
      })
    end
  else
    local p = {
      session_id = session_id,
      direction = "horizontal",
      side = "before",
      ratio = ratio,
      focus = true,
      layout = new_layout,
    }
    if anchor_id then
      p.anchor_id = anchor_id
    end
    created, err = rex.call("session.new_split", p)
    if not created then
      rex.call("session.attach", { session_id = session_id })
      created, err = rex.call("session.new_split", p)
    end
  end
  if type(created) ~= "table" or type(created.block_ids) ~= "table" or not created.block_ids[1] then
    return nil, "err.create_panel_failed", { error = tostring(err or "") }
  end
  panel_block_id = created.block_ids[1]
  if old then
    -- Let the old panel receive this response before closing its block.
    pending_close = { info = old, ticks = 1 }
  end
  return { ok = true, layout = layout, panel_block_id = panel_block_id }
end

function actions.close_panel()
  local view = get_view()
  local info = find_panel(view)
  if info then
    close_panel_info(info)
  end
  closing = true
  return { ok = true }
end

function actions.shutdown()
  closing = true
  return { ok = true }
end

function actions.ping()
  return { pong = true }
end

function actions.health()
  return {
    ok = true,
    session_id = session_id,
    window_id = window_id,
    panel_block_id = panel_block_id,
  }
end

function actions.insert(params)
  return send_to_terminal(params.command, false)
end

function actions.run(params)
  return send_to_terminal(params.command, true)
end

local function send_response(line)
  if helper then
    local ok, err = pcall(function()
      helper:write(line .. "\n")
    end)
    if not ok then
      log("write response failed: " .. tostring(err))
    end
  end
end

local function dispatch(req)
  local method = req.method
  if type(method) ~= "string" then
    return { id = req.id, ok = false, error = "method is required", error_code = "err.method_required" }
  end
  local handler = actions[method]
  if not handler then
    return { id = req.id, ok = false, error = "unknown method: " .. method, error_code = "err.unknown_method" }
  end
  local params = type(req.params) == "table" and req.params or {}
  local ok, result, err, err_params = pcall(handler, params)
  if not ok then
    return { id = req.id, ok = false, error = tostring(result) }
  end
  if err then
    return {
      id = req.id,
      ok = false,
      error = tostring(err),
      error_code = tostring(err),
      error_params = type(err_params) == "table" and err_params or {},
    }
  end
  return { id = req.id, ok = true, result = result or {} }
end

local function on_helper_stdout(chunk)
  if type(chunk) ~= "string" then
    return
  end
  stdout_buf = stdout_buf .. chunk
  while true do
    local nl = stdout_buf:find("\n", 1, true)
    if not nl then
      break
    end
    local line = trim(stdout_buf:sub(1, nl - 1))
    stdout_buf = stdout_buf:sub(nl + 1)
    if line ~= "" then
      local ok, req = pcall(rex.json.decode, line)
      if ok and type(req) == "table" then
        local resp = dispatch(req)
        local enc_ok, encoded = pcall(rex.json.encode, resp)
        if enc_ok then
          send_response(encoded)
        else
          log("encode response failed: " .. tostring(encoded))
        end
      else
        log("invalid request JSON from helper: " .. line)
      end
    end
  end
end

local function on_helper_stderr(chunk)
  if type(chunk) == "string" and chunk ~= "" then
    log("helper stderr: " .. trim(chunk))
  end
end

local function own_helper_pid()
  if helper and helper.pid then
    return helper.pid
  end
  return nil
end

local function cleanup()
  if helper and helper.kill then
    pcall(function()
      helper:kill()
    end)
  end
  if sock ~= "" then
    if not IS_WINDOWS then
      pcall(os.remove, sock)
    end
    pcall(os.remove, pid_file_path())
  end
end

local function tick()
  if closing then
    cleanup()
    rex.stop(0)
    return
  end
  local pid = own_helper_pid()
  if pid then
    local r
    if IS_WINDOWS then
      r = rex.exec({ "tasklist", "/FI", "PID eq " .. tostring(pid), "/NH" })
      if r and r.ok and type(r.stdout) == "string" then
        r = { ok = r.stdout:find(tostring(pid), 1, true) ~= nil }
      end
    else
      r = rex.exec({ "kill", "-0", tostring(pid) })
    end
    if not r or not r.ok then
      log("helper process is gone; exiting")
      cleanup()
      rex.stop(2)
      return
    end
  end
  if pending_close then
    pending_close.ticks = pending_close.ticks - 1
    if pending_close.ticks <= 0 then
      local info = pending_close.info
      pending_close = nil
      close_panel_info(info)
    end
  end
  local view = get_view()
  local info = find_panel(view)
  if info then
    seen_panel = true
  elseif seen_panel and not pending_close then
    log("panel block is gone; exiting")
    cleanup()
    rex.stop(0)
    return
  else
    startup_ticks = startup_ticks + 1
    if startup_ticks >= 40 then
      log("panel never appeared; exiting")
      cleanup()
      rex.stop(0)
      return
    end
  end
end

if sock == "" or session_id == "" or panel_bin == "" then
  rex.log("rex-snippets bridge: missing required arguments (sock/session_id/panel_bin)")
  rex.stop(2)
  return
end

local started, h_or_err = pcall(function()
  return rex.exec.start({ panel_bin, "bridge-helper", sock }, {
    stdin = true,
    cwd = home,
    stdout = on_helper_stdout,
    stderr = on_helper_stderr,
  })
end)
if not started or not h_or_err then
  rex.log("rex-snippets bridge: failed to start helper: " .. tostring(h_or_err))
  rex.stop(2)
  return
end
helper = h_or_err

rex.every(0.5, tick)
