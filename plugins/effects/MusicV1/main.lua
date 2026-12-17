-- Audio Sync (V1 style). Copyright (C) zerorgb contributors. AGPL-3.0-or-later.
-- Original implementation of eight audio-reactive modes; it is not derived from the Skydimo V1
-- effect.
local layout = require("lib.layout")

local plugin = {}

local floor, abs, max, min = math.floor, math.abs, math.max, math.min

local BANDS = 16
-- First and last of the 256 linear bins used for the bands (roughly 100 Hz .. 16 kHz).
local BIN_LO, BIN_HI = 1, 170

local mode, sensitivity = 1, 1.0

local L = nil
local L_key = ""

local band = {} -- smoothed band levels 0..1
local band_edge = {}
local level = 0.0 -- smoothed overall level
local bass = 0.0 -- smoothed bass level
local bass_avg = 0.0 -- slow average, the beat threshold
local beat_cool = 0
local flash = 0.0
local hue_shift = 0.0
local peak, peak_hold = 0.0, 0
local chase_pos = 0.0
local zero = {}
for i = 1, 256 do zero[i] = 0 end

do
  -- Log-spaced band edges over the bin range, at least one bin each.
  local prev = BIN_LO
  for b = 0, BANDS do
    local e = floor(BIN_LO * (BIN_HI / BIN_LO) ^ (b / BANDS) + 0.5)
    if b > 0 and e <= prev then e = prev + 1 end
    band_edge[b] = e
    prev = e
  end
  for b = 1, BANDS do band[b] = 0 end
end

function plugin.on_params(p)
  if type(p) ~= "table" then return end
  if type(p.mode) == "number" then mode = max(1, min(8, floor(p.mode + 0.5))) end
  if type(p.sensitivity) == "number" then sensitivity = max(0.2, min(3, p.sensitivity)) end
end

local function clamp01(x)
  if x < 0 then return 0 end
  if x > 1 then return 1 end
  return x
end

--- Reads the spectrum and updates the smoothed levels and the beat detector.
local function analyse()
  local bins, amp = zero, 0
  if audio and type(audio.capture) == "function" then
    local frame = audio.capture(2)
    if type(frame) == "table" and type(frame.bins) == "table" then
      bins = frame.bins
      amp = frame.amplitude or 0
    end
  end
  local sum = 0
  for b = 1, BANDS do
    local lo, hi = band_edge[b - 1], band_edge[b]
    local s = 0
    for i = lo, hi - 1 do s = s + (bins[i + 1] or 0) end
    local v = clamp01(s / (hi - lo) * sensitivity)
    local old = band[b]
    band[b] = v > old and v or old * 0.85 + v * 0.15
    sum = sum + band[b]
  end
  local target = clamp01(amp * sensitivity)
  level = target > level and target or level * 0.9 + target * 0.1
  local energy = sum / BANDS
  bass = (band[1] + band[2] + band[3]) / 3
  -- Beat: the bass jumps clearly above its slow average.
  if beat_cool > 0 then beat_cool = beat_cool - 1 end
  local beat = false
  if bass > bass_avg * 1.3 + 0.08 and beat_cool == 0 then
    beat = true
    beat_cool = 12
  end
  bass_avg = bass_avg * 0.97 + bass * 0.03
  return beat, energy
end

--- Band level at position u (0..1), interpolated.
local function band_at(u)
  local f = u * (BANDS - 1) + 1
  local i = floor(f)
  local t = f - i
  local a, b = band[i] or 0, band[min(i + 1, BANDS)] or 0
  return a + (b - a) * t
end

local function render(buffer, beat, energy)
  local count, m = L.count, L.m
  local denom = max(m - 1, 1)
  local cell, kk = L.cell, L.k

  if beat then
    flash = 1
    hue_shift = (hue_shift + 47) % 360
  end

  if mode == 1 then
    -- Spectrum bars: each LED is the level of its band, blue (quiet) to red (loud).
    for j = 1, count do
      local v = band_at(kk[j] / denom)
      buffer:set_hsv(cell[j], 240 - v * 240, 1, clamp01(v * 1.3))
    end
  elseif mode == 2 then
    -- VU meter from the centre outwards, green to red.
    for j = 1, count do
      local c = abs(kk[j] / denom * 2 - 1)
      if c <= level then
        buffer:set_hsv(cell[j], 120 - c * 120, 1, 1)
      else
        buffer:set(cell[j], 0, 0, 0)
      end
    end
  elseif mode == 3 then
    -- Whole strip flashes on every beat and fades out.
    for j = 1, count do
      buffer:set_hsv(cell[j], hue_shift, 0.35 + 0.65 * (1 - flash), flash)
    end
    flash = flash * 0.88
  elseif mode == 4 then
    -- Bass drives brightness; the hue steps on every beat.
    local v = 0.1 + 0.9 * clamp01(bass * 1.2)
    for j = 1, count do
      buffer:set_hsv(cell[j], (hue_shift + kk[j] / denom * 30) % 360, 1, v)
    end
  elseif mode == 5 then
    -- Rainbow along the strip, each position as bright as its band.
    for j = 1, count do
      local u = kk[j] / denom
      buffer:set_hsv(cell[j], u * 300, 1, clamp01(0.04 + band_at(u) * 1.2))
    end
  elseif mode == 6 then
    -- A dim level bar with a bright peak dot that holds and then falls.
    if level >= peak then
      peak = level
      peak_hold = 30
    elseif peak_hold > 0 then
      peak_hold = peak_hold - 1
    else
      peak = max(0, peak - 0.012)
    end
    local peak_k = peak * (m - 1)
    for j = 1, count do
      local k = kk[j]
      local u = k / denom
      if abs(k - peak_k) < 1.2 and peak > 0.02 then
        buffer:set(cell[j], 255, 255, 255)
      elseif u <= level then
        buffer:set_hsv(cell[j], 200 - u * 160, 1, 0.55)
      else
        buffer:set(cell[j], 0, 0, 0)
      end
    end
  elseif mode == 7 then
    -- A comet chasing round the strip, faster the louder the music.
    chase_pos = (chase_pos + (0.05 + energy * 1.2 * sensitivity) * m / 60) % m
    local len = max(4, m * 0.15)
    for j = 1, count do
      local behind = (chase_pos - kk[j]) % m
      if behind <= len then
        local v = 1 - behind / len
        buffer:set_hsv(cell[j], (chase_pos / m) * 360, 1, v * v)
      else
        buffer:set(cell[j], 0, 0, 0)
      end
    end
  else
    -- Spectrum mirrored around the centre: bass in the middle, treble at the ends.
    for j = 1, count do
      local c = abs(kk[j] / denom * 2 - 1)
      local v = band_at(c)
      buffer:set_hsv(cell[j], 280 - c * 200, 1, clamp01(v * 1.3))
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
  local beat, energy = analyse()
  render(buffer, beat, energy)
end

return plugin
