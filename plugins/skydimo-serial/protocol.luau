-- Pure helpers of the Skydimo serial protocol; no device access, so they can be unit-tested.
-- Protocol and model table ported from the MIT-licensed Skydimo controller (see NOTICE).

local P = {}

------------------------------------------------------------------------------------------
-- Identify
------------------------------------------------------------------------------------------

P.IDENTIFY_COMMAND = "Moni-A"
-- Longest accepted reply (without the line ending) and the read loop of the identify exchange.
P.IDENTIFY_MAX_BYTES = 63
P.IDENTIFY_READS = 10
P.IDENTIFY_READ_MS = 50

-- Parses the reply to `Moni-A`: `SK<4 chars>[,<serial bytes>]` ended by CR / LF.
-- Returns `model, serial` (model upper-cased, 6 characters like "SK0134"; serial is the hex
-- encoding of the bytes after the comma, or nil), or nil when the reply is not a Skydimo's.
function P.parse_identity(reply)
	local line = string.match(reply, "^([^\r\n]*)")
	if line == nil or #line < 6 or string.sub(line, 1, 2) ~= "SK" then
		return nil
	end
	local model = string.upper(string.sub(line, 1, 6))
	if not string.match(model, "^SK[%w]+$") then
		return nil
	end
	local serial = nil
	if string.sub(line, 7, 7) == "," and #line > 7 then
		local hex = {}
		for i = 8, #line do
			hex[#hex + 1] = string.format("%02x", string.byte(line, i))
		end
		serial = table.concat(hex)
	end
	return model, serial
end

------------------------------------------------------------------------------------------
-- Models
------------------------------------------------------------------------------------------

-- Layouts: how the hardware zones sit around the monitor, seen from the front.
--   perimeter3: Z1 right side (bottom to top), Z2 top edge (right to left),
--               Z3 left side (top to bottom).
--   perimeter4: perimeter3 plus Z4, the bottom edge (left to right).
--   sides2:     Z1 left side (bottom to top), Z2 right side (top to bottom).
--   strip1:     one free-form strip, no screen position.
local MODELS = {
	-- Perimeter3
	SK0121 = { "perimeter3", 13, 25, 13 },
	SK0124 = { "perimeter3", 14, 26, 14 },
	SK0127 = { "perimeter3", 17, 31, 17 },
	SK0132 = { "perimeter3", 20, 37, 20 },
	SK0134 = { "perimeter3", 15, 41, 15 },
	SK0149 = { "perimeter3", 19, 69, 19 },
	SKA124 = { "perimeter3", 18, 34, 18 },
	SKA127 = { "perimeter3", 20, 41, 20 },
	SKA132 = { "perimeter3", 25, 45, 25 },
	SKA134 = { "perimeter3", 21, 51, 21 },
	-- Perimeter4
	SK0L21 = { "perimeter4", 13, 25, 13, 25 },
	SK0L24 = { "perimeter4", 14, 26, 14, 26 },
	SK0L27 = { "perimeter4", 17, 31, 17, 31 },
	SK0L32 = { "perimeter4", 20, 37, 20, 37 },
	SK0L34 = { "perimeter4", 15, 41, 15, 41 },
	SKB124 = { "perimeter4", 18, 34, 18, 34 },
	SKB127 = { "perimeter4", 20, 41, 20, 41 },
	SKB132 = { "perimeter4", 25, 44, 25, 44 },
	SKB134 = { "perimeter4", 21, 50, 21, 50 },
	-- Sides2
	SK0201 = { "sides2", 20, 20 },
	SK0202 = { "sides2", 30, 30 },
	SK0204 = { "sides2", 25, 25 },
	SK0F01 = { "sides2", 29, 29 },
	SK0F02 = { "sides2", 25, 25 },
	-- Strip1
	SK0402 = { "strip1", 72 },
	SK0403 = { "strip1", 96 },
	SK0404 = { "strip1", 144 },
	SK0801 = { "strip1", 2 },
	SK0802 = { "strip1", 18 },
	SK0803 = { "strip1", 10 },
	SK0901 = { "strip1", 14 },
	SK0E01 = { "strip1", 16 },
	SK0H01 = { "strip1", 2 },
	SK0H02 = { "strip1", 4 },
	SK0K01 = { "strip1", 120 },
	SK0K02 = { "strip1", 15 },
	SK0M01 = { "strip1", 24 },
	SK0N01 = { "strip1", 256 },
	SK0N02 = { "strip1", 1024 },
	SK0N03 = { "strip1", 253 },
	SK0S01 = { "strip1", 32 },
}

-- Models that are not in the table are driven as one linear strip of this many LEDs.
P.UNKNOWN_LEDS = 60

-- Returns `{ layout = ..., zones = { n1, n2, ... }, total = n, known = bool }` for a model.
function P.layout(model)
	local m = MODELS[model]
	if m == nil then
		return { layout = "strip1", zones = { P.UNKNOWN_LEDS }, total = P.UNKNOWN_LEDS, known = false }
	end
	local zones, total = {}, 0
	for i = 2, #m do
		zones[#zones + 1] = m[i]
		total = total + m[i]
	end
	return { layout = m[1], zones = zones, total = total, known = true }
end

-- Screen position of every LED, in LED index order, as `{ {x, y}, ... }` (0..1, x right,
-- y down): evenly spaced along each edge, sides at x = 0 / 1, top at y = 0, bottom at y = 1,
-- corners skipped. Returns nil for layouts that do not surround a screen.
function P.positions(layout)
	local zones = layout.zones
	local out = {}
	local function along(n, f)
		for i = 0, n - 1 do
			local t = (i + 0.5) / n
			out[#out + 1] = f(t)
		end
	end
	local kind = layout.layout
	if kind == "perimeter3" or kind == "perimeter4" then
		along(zones[1], function(t) return { 1, 1 - t } end) -- right side, bottom to top
		along(zones[2], function(t) return { 1 - t, 0 } end) -- top edge, right to left
		along(zones[3], function(t) return { 0, t } end) -- left side, top to bottom
		if kind == "perimeter4" then
			along(zones[4], function(t) return { t, 1 } end) -- bottom edge, left to right
		end
	elseif kind == "sides2" then
		along(zones[1], function(t) return { 0, 1 - t } end) -- left side, bottom to top
		along(zones[2], function(t) return { 1, t } end) -- right side, top to bottom
	else
		return nil
	end
	return out
end

------------------------------------------------------------------------------------------
-- Frames
------------------------------------------------------------------------------------------

P.HEADER_LEN = 6

-- Frame: 0x41 0x64 0x61 0x00, LED count (big endian u16), then one RGB triplet per LED.
-- `colors` is a buffer of 3 * leds bytes (or nil for all black). Returns a new buffer.
function P.encode_frame(leds, colors)
	local frame = buffer.create(P.HEADER_LEN + leds * 3)
	P.fill_frame(frame, leds, colors)
	return frame
end

-- Same as encode_frame into an existing buffer of the right size (reused every frame).
function P.fill_frame(frame, leds, colors)
	buffer.writeu8(frame, 0, 0x41)
	buffer.writeu8(frame, 1, 0x64)
	buffer.writeu8(frame, 2, 0x61)
	buffer.writeu8(frame, 3, 0x00)
	buffer.writeu8(frame, 4, bit32.rshift(leds, 8))
	buffer.writeu8(frame, 5, bit32.band(leds, 0xFF))
	if colors ~= nil then
		buffer.copy(frame, P.HEADER_LEN, colors, 0, leds * 3)
	else
		buffer.fill(frame, P.HEADER_LEN, 0, leds * 3)
	end
end

-- The last frame is written again when nothing was sent for this long: the strip stops
-- showing a frame it is not refreshed.
P.KEEPALIVE_MS = 500

-- `now` and `last_write` are zrgb.clock() milliseconds; `last_write` is nil before the first frame.
function P.keepalive_due(now, last_write)
	return last_write ~= nil and now - last_write >= P.KEEPALIVE_MS
end

-- Highest frame rate the serial link carries: 8N1 at `baud`, with 25% and 2 ms of slack.
function P.max_fps(leds, baud)
	local bytes = P.HEADER_LEN + leds * 3
	local frame_ms = bytes * 10 * 1000 / baud * 1.25 + 2
	return math.max(1, math.min(30, math.floor(1000 / frame_ms)))
end

return P
