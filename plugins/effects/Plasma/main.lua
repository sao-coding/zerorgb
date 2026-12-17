-- Hypnotic Plasma. Copyright (C) zerorgb contributors. AGPL-3.0-or-later.
-- Original effect (classic sum-of-sines plasma), not derived from any other plugin.
local plugin = {}

local sin, sqrt, floor = math.sin, math.sqrt, math.floor
local TAU = math.pi * 2

local speed = 1000
local phase = 0.0

function plugin.on_params(p)
  if type(p) == "table" and type(p.speed) == "number" then
    speed = math.max(1, math.min(5000, p.speed))
  end
end

function plugin.on_tick(_, buffer, width, height)
  local n = buffer:len()
  if n <= 0 then return end
  if type(width) ~= "number" or width <= 0 then width = n end
  if type(height) ~= "number" or height <= 0 then height = 1 end

  phase = phase + (speed / 1000) * 1.5 / 60
  local t = phase
  local wx = math.max(width - 1, 1)
  local wy = math.max(height - 1, 1)
  local sparse_ok = type(buffer.is_active) == "function"

  for i = 1, n do
    if not sparse_ok or buffer:is_active(i) then
      local x = ((i - 1) % width) / wx
      local y = floor((i - 1) / width) / wy
      -- Four travelling waves: horizontal, vertical, diagonal and a ring around a moving centre.
      local cx = x - 0.5 + 0.35 * sin(t * 0.6)
      local cy = y - 0.5 + 0.35 * sin(t * 0.45 + 1.0)
      local v = sin(x * TAU * 1.2 + t)
        + sin(y * TAU * 1.6 - t * 1.3)
        + sin((x + y) * TAU * 0.9 + t * 0.7)
        + sin(sqrt(cx * cx + cy * cy) * TAU * 2.2 - t * 1.1)
      -- v is in -4..4; map to a full hue turn and let the palette drift slowly.
      local hue = ((v / 8 + 0.5) * 360 + t * 20) % 360
      buffer:set_hsv(i, hue, 1.0, 1.0)
    end
  end
end

return plugin
