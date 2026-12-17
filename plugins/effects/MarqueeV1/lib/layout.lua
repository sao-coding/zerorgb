-- Copyright (C) zerorgb contributors. AGPL-3.0-or-later. Original code.
--
-- Orders the lit cells of a zone along "the strip": a strip keeps its LED order, a plain matrix
-- is read column by column, and a sparse matrix (LEDs on the frame of a screen) is walked around
-- its perimeter starting at the bottom right, up the right side, along the top and down the left.
local layout = {}

--- @return table { count, cell = {buffer index}, k = {0-based position}, m = number of positions }
function layout.build(buffer, width, height)
  local n = buffer:len()
  local out = { count = 0, cell = {}, k = {}, m = 1 }
  if type(width) ~= "number" or width <= 0 then width = n end
  if type(height) ~= "number" or height <= 0 then height = 1 end

  if height == 1 or width == 1 then
    for i = 1, n do
      out.cell[i] = i
      out.k[i] = i - 1
    end
    out.count = n
    out.m = n
    return out
  end

  local sparse = false
  for i = 1, n do
    if not buffer:is_active(i) then
      sparse = true
      break
    end
  end

  if not sparse then
    local c = 0
    for i = 1, n do
      c = c + 1
      out.cell[c] = i
      out.k[c] = (i - 1) % width
    end
    out.count = c
    out.m = width
    return out
  end

  local cx, cy = (width - 1) / 2, (height - 1) / 2
  local hx, hy = math.max(cx, 0.5), math.max(cy, 0.5)
  local items = {}
  for i = 1, n do
    if buffer:is_active(i) then
      local x = (i - 1) % width
      local y = math.floor((i - 1) / width)
      local nx, ny = (x - cx) / hx, (y - cy) / hy
      local d
      if math.abs(nx) >= math.abs(ny) then
        if nx > 0 then
          d = (height - 1) - y
        else
          d = (height - 1) + (width - 1) + y
        end
      elseif ny < 0 then
        d = (height - 1) + (width - 1 - x)
      else
        d = 2 * (height - 1) + (width - 1) + x
      end
      items[#items + 1] = { i = i, d = d }
    end
  end
  table.sort(items, function(a, b)
    if a.d ~= b.d then return a.d < b.d end
    return a.i < b.i
  end)
  for j = 1, #items do
    out.cell[j] = items[j].i
    out.k[j] = j - 1
  end
  out.count = #items
  out.m = #items
  return out
end

return layout
