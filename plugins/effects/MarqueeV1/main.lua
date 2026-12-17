-- Marquee (V1 style). Copyright (C) zerorgb contributors. AGPL-3.0-or-later.
-- Original implementation of seven marquee patterns; it is not derived from the Skydimo V1 effect.
local layout = require("lib.layout")

local plugin = {}

local floor, max, min = math.floor, math.max, math.min

local mode, speed = 1, 45
local pos = 0.0 -- position in LEDs, advances with speed
local clock = 0.0 -- seconds, for slow hue drift
local L = nil
local L_key = ""

function plugin.on_params(p)
  if type(p) ~= "table" then return end
  if type(p.mode) == "number" then mode = max(1, min(7, floor(p.mode + 0.5))) end
  if type(p.speed) == "number" then speed = max(1, p.speed) end
end


--- Brightness of a dot with a trailing tail behind it (`behind` = positions the dot has passed).
local function tail(behind, len)
  if behind < 0 or behind > len then return 0 end
  local v = 1 - behind / len
  return v * v
end

local function render(buffer)
  local count, m = L.count, L.m
  local cell, kk = L.cell, L.k
  local drift = clock * 30

  for j = 1, count do
    local k = kk[j]
    local h, s, v = 0, 1, 0

    if mode == 1 then
      -- One dot with a short tail running around the strip.
      local behind = (pos - k) % m
      v = tail(behind, max(3, m * 0.08))
      h = drift

    elseif mode == 2 then
      -- Several evenly spaced dots, each with its own colour.
      local gap = max(4, floor(m / 6 + 0.5))
      local behind = (pos - k) % gap
      v = tail(behind, max(2, gap * 0.4))
      local which = floor(((pos - k) % m) / gap)
      h = which * 55 + drift

    elseif mode == 3 then
      -- A dot bouncing between the two ends.
      local span = max(m - 1, 1)
      local t = pos % (2 * span)
      local head = t <= span and t or 2 * span - t
      local forward = t <= span
      local behind = forward and (head - k) or (k - head)
      v = tail(behind, max(3, m * 0.1))
      h = (head / span) * 240 + drift

    elseif mode == 4 then
      -- Theatre chase: every third LED lit, the pattern creeping along.
      v = ((k - floor(pos)) % 3 == 0) and 1 or 0
      h = 200 + drift

    elseif mode == 5 then
      -- Alternating blocks, one hue per block, marching along.
      local seg = max(2, floor(m / 8 + 0.5))
      local block = floor((k + pos) / seg)
      v = (block % 2 == 0) and 1 or 0
      h = block * 45

    elseif mode == 6 then
      -- Two dots start at the ends and meet in the middle.
      local half = max(m / 2, 1)
      local head = pos % half
      local len = max(3, m * 0.08)
      v = max(tail(head - k, len), tail(k - (m - 1 - head), len))
      h = (head / half) * 120 + 180

    else
      -- A bar that fills from the start and then empties again, colour following the position.
      local t = pos % (2 * m)
      local lit
      if t < m then lit = k < t else lit = k >= t - m end
      v = lit and 1 or 0
      h = (k / max(m - 1, 1)) * 240
    end

    if v <= 0 then
      buffer:set(cell[j], 0, 0, 0)
    else
      buffer:set_hsv(cell[j], h % 360, s, min(1, v))
    end
  end
end

function plugin.on_tick(_, buffer, width, height)
  local n = buffer:len()
  if n <= 0 then return end
  local key = n .. ":" .. tostring(width) .. "x" .. tostring(height)
  if key ~= L_key then
    L = layout.build(buffer, width, height)
    L_key = key
  end
  if L.count == 0 then return end
  render(buffer)
  -- 45 -> the dot crosses the strip in about 4 seconds.
  pos = pos + (speed / 45) * 0.25 * L.m / 60
  if pos > 1.0e6 then pos = pos % (2 * L.m) end
  clock = clock + 1 / 60
end

return plugin
