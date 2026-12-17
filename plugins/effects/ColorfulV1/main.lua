-- Rainbow Effect (V1 style). Copyright (C) zerorgb contributors. AGPL-3.0-or-later.
-- Original implementation of eight colour modes; it is not derived from the Skydimo V1 effect.
local layout = require("lib.layout")

local plugin = {}

local floor, sin, abs, max, min = math.floor, math.sin, math.abs, math.max, math.min

local mode, speed, range = 1, 50, 1.0
local colors = { { 255, 255, 255 }, { 255, 0, 0 } }

local phase = 0.0 -- 0..1, advances with speed
local L = nil
local L_key = ""
local sparks = nil -- mode 7 state
local seed = 12345

local function rand()
  seed = (seed * 1103515245 + 12345) % 2147483648
  return seed / 2147483648
end

local function parse_hex(value)
  if type(value) ~= "string" then return nil end
  local hex = value:gsub("%s+", ""):gsub("^#", "")
  if #hex ~= 6 or hex:find("[^%x]") then return nil end
  return { tonumber(hex:sub(1, 2), 16), tonumber(hex:sub(3, 4), 16), tonumber(hex:sub(5, 6), 16) }
end

function plugin.on_params(p)
  if type(p) ~= "table" then return end
  if type(p.mode) == "number" then mode = max(1, min(8, floor(p.mode + 0.5))) end
  if type(p.speed) == "number" then speed = max(0, p.speed) end
  if type(p.range) == "number" then range = max(0.1, min(1, p.range)) end
  if type(p.colors) == "table" then
    local list = {}
    for i = 1, #p.colors do
      local c = parse_hex(p.colors[i])
      if c then list[#list + 1] = c end
    end
    if #list >= 1 then
      if #list == 1 then list[2] = { 0, 0, 0 } end
      colors = list
    end
  end
end

--- Smooth cyclic sample of the user colours, pos in [0, 1).
local function palette(pos)
  local n = #colors
  local f = (pos % 1) * n
  local i = floor(f)
  local t = f - i
  local a, b = colors[i % n + 1], colors[(i + 1) % n + 1]
  return floor(a[1] + (b[1] - a[1]) * t + 0.5), floor(a[2] + (b[2] - a[2]) * t + 0.5), floor(a[3] + (b[3] - a[3]) * t + 0.5)
end

local function scaled(r, g, b, v)
  return floor(r * v + 0.5), floor(g * v + 0.5), floor(b * v + 0.5)
end

local function render(buffer)
  local count, m = L.count, L.m
  local denom = max(m - 1, 1)
  local cell, kk = L.cell, L.k

  if mode == 1 then
    -- Flowing rainbow along the strip.
    for j = 1, count do
      local u = kk[j] / denom
      buffer:set_hsv(cell[j], (u * range * 360 + phase * 360) % 360, 1, 1)
    end
  elseif mode == 2 then
    -- Mood: the whole strip drifts slowly through hues while its brightness breathes.
    local breathe = 0.6 + 0.4 * sin(phase * 6.2832 * 4)
    for j = 1, count do
      local u = kk[j] / denom
      buffer:set_hsv(cell[j], (phase * 360 * 0.5 + u * 40) % 360, 0.9, breathe)
    end
  elseif mode == 3 then
    -- A gradient of the user colours that travels along the strip.
    for j = 1, count do
      local u = kk[j] / denom
      buffer:set(cell[j], palette(u * range - phase))
    end
  elseif mode == 4 then
    -- Wipe: each colour pushes the previous one out, front to back.
    local n = #colors
    local f = phase * n
    local idx = floor(f)
    local front = f - idx
    local cur, prev = colors[idx % n + 1], colors[(idx - 1) % n + 1]
    local edge = 0.02 + 0.1 * range
    local e = -edge + front * (1 + 2 * edge)
    for j = 1, count do
      local u = kk[j] / denom
      local t = max(0, min(1, (e - u) / edge + 0.5))
      buffer:set(
        cell[j],
        floor(prev[1] + (cur[1] - prev[1]) * t + 0.5),
        floor(prev[2] + (cur[2] - prev[2]) * t + 0.5),
        floor(prev[3] + (cur[3] - prev[3]) * t + 0.5)
      )
    end
  elseif mode == 5 then
    -- Rainbow that spreads from the centre outwards.
    for j = 1, count do
      local c = abs(kk[j] / denom * 2 - 1)
      buffer:set_hsv(cell[j], (c * range * 360 - phase * 360) % 360, 1, 1)
    end
  elseif mode == 6 then
    -- Two colours chasing each other in alternating blocks.
    local a, b = colors[1], colors[2] or colors[1]
    local seg = max(2, floor(m * 0.1 * range + 0.5))
    local shift = floor(phase * m * 2)
    for j = 1, count do
      if floor((kk[j] + shift) / seg) % 2 == 0 then
        buffer:set(cell[j], a[1], a[2], a[3])
      else
        buffer:set(cell[j], b[1], b[2], b[3])
      end
    end
  elseif mode == 7 then
    -- Twinkling sparkles in the user colours.
    if not sparks or #sparks.v ~= count then
      sparks = { v = {}, c = {} }
      for j = 1, count do
        sparks.v[j] = 0
        sparks.c[j] = 1
      end
    end
    local rate = 0.01 + 0.04 * (speed / 50)
    local decay = 0.93
    local n = #colors
    for j = 1, count do
      local v = sparks.v[j] * decay
      if rand() < rate then
        v = 1
        sparks.c[j] = floor(rand() * n) % n + 1
      end
      sparks.v[j] = v
      local c = colors[sparks.c[j]]
      buffer:set(cell[j], scaled(c[1], c[2], c[3], v * v))
    end
  else
    -- Whole strip cycles through the rainbow together.
    for j = 1, count do
      buffer:set_hsv(cell[j], (phase * range * 360) % 360, 1, 1)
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
    sparks = nil
  end
  if L.count == 0 then return end
  render(buffer)
  phase = (phase + speed / 50 * 0.1 / 60) % 1
end

return plugin
