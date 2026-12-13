-- Pure protocol code of the Royuan "legacy" keyboard profile (no device access, unit-testable).
-- Ported from OpenRGB (GPL-2.0-or-later) at commit 8e12f5b645977b1445a01595d0fe9942b04d8e0e:
--   Controllers/RoyuanKeyboardController/RoyuanKeyboardController.cpp (EpomakerLegacy profile,
--   SendUpdate, CalculateChecksum) and EpomakerController/*. See NOTICE.

local R = {}

R.REPORT_ID = 0x00
R.PACKET_LEN = 65 -- report id + 64 data bytes
R.CMD_SET_LED_PARAMS = 0x07 -- the ONLY command this plugin ever sends

R.DAZZLE_SINGLE = 0x07
R.DAZZLE_RANDOM = 0x08
R.BRIGHTNESS_MAX = 4
R.BRIGHTNESS_DEFAULT = 4
R.SPEED_DEFAULT = 4

-- Checksum "NextPowerOfTwo": sum of bytes 1..8 (command .. blue), p = smallest power of two >= sum
-- (starting at 1), checksum = (p - sum - 1) & 0xFF.
function R.checksum(bytes, first, last)
	local sum = 0
	for i = first, last do
		sum = sum + bytes[i]
	end
	local p = 1
	while p < sum do
		p = p * 2
	end
	return bit32.band(p - sum - 1, 0xFF)
end

-- Build the 65 byte SET_LED_PARAMS feature report. Index 1 of the Lua array = report id
-- (buffer offset 0); the OpenRGB "byte N after the report id" is array index N + 1.
-- state = { mode, speed, brightness, option, dazzle, r, g, b }
function R.build_packet(state)
	local b = table.create(R.PACKET_LEN, 0)
	b[1] = R.REPORT_ID
	b[2] = R.CMD_SET_LED_PARAMS
	b[3] = state.mode
	b[4] = state.speed
	b[5] = state.brightness
	b[6] = bit32.bor(state.option, state.dazzle)
	b[7] = state.r
	b[8] = state.g
	b[9] = state.b
	b[10] = R.checksum(b, 2, 9)
	return b
end

-- Hardware modes, copied from RGBController_EpomakerController.cpp / EpomakerController.h.
--   id        effect id suffix ("hw:" .. id)
--   mode      value of byte 2
--   speed     maximum speed value, nil = the mode has no speed (OpenRGB sends 0)
--   colors    1 = single colour supported, 0 = the colour byte is ignored
--   random    true = the mode supports the random/rainbow ("dazzle") colouring
--   options   list of { id suffix, option byte, name key }; first entry is the default (0x00)
-- "Off" (0x00) and "Always on" (0x01) are driven by the host's off / static modes. Light shadow
-- (0x15) is in EpomakerController.h but OpenRGB never registers it as a mode, so it is not offered.
R.MODES = {
	{ id = "breathing", mode = 0x02, speed = 5, colors = 1, random = false },
	{ id = "spectrum_cycle", mode = 0x03, speed = 4, colors = 0, random = false },
	{
		id = "drift", mode = 0x04, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "right" }, { "_left", 0x10, "left" }, { "_down", 0x20, "down" }, { "_up", 0x30, "up" } },
	},
	{ id = "waves_ripple", mode = 0x05, speed = nil, colors = 1, random = true },
	{ id = "stars_twinkle", mode = 0x06, speed = 5, colors = 1, random = true },
	{
		id = "steady_stream", mode = 0x07, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "zigzag" }, { "_return", 0x10, "return" } },
	},
	{ id = "reactive", mode = 0x08, speed = 5, colors = 1, random = true },
	{ id = "peaks_rising", mode = 0x09, speed = 5, colors = 1, random = true },
	{ id = "sine_wave", mode = 0x0A, speed = 5, colors = 1, random = true },
	{
		id = "caispring_surging", mode = 0x0B, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "out" }, { "_in", 0x10, "in" } },
	},
	{
		id = "flowers_blooming", mode = 0x0C, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "right" }, { "_left", 0x10, "left" } },
	},
	{ id = "laser", mode = 0x0E, speed = 5, colors = 1, random = true },
	{
		id = "peak_turn", mode = 0x0F, speed = 4, colors = 1, random = true,
		options = { { "", 0x00, "anticlockwise" }, { "_clockwise", 0x10, "clockwise" } },
	},
	{ id = "inclined_rain", mode = 0x10, speed = 5, colors = 1, random = true },
	{ id = "snow", mode = 0x11, speed = 4, colors = 1, random = true },
	{ id = "meteor", mode = 0x12, speed = 4, colors = 1, random = true },
	{ id = "through_the_snow", mode = 0x13, speed = 4, colors = 1, random = true },
}

-- Flattened effect list: one entry per (mode, option) with the full effect id.
function R.effects()
	local list = {}
	for _, m in ipairs(R.MODES) do
		if m.options then
			for _, o in ipairs(m.options) do
				list[#list + 1] = { id = "hw:" .. m.id .. o[1], base = m.id, spec = m, option = o[2], option_key = o[3], variant = o[1] ~= "" }
			end
		else
			list[#list + 1] = { id = "hw:" .. m.id, base = m.id, spec = m, option = 0x00, option_key = nil, variant = false }
		end
	end
	return list
end

local function clamp(v, lo, hi)
	if v < lo then
		return lo
	elseif v > hi then
		return hi
	end
	return v
end

-- Host 0..100 -> device 0..max (rounded).
function R.scale(percent, max)
	if type(percent) ~= "number" then
		return nil
	end
	return clamp(math.floor(clamp(percent, 0, 100) * max / 100 + 0.5), 0, max)
end

local function byte(v)
	if type(v) ~= "number" then
		return 0
	end
	return clamp(math.floor(v), 0, 255)
end

-- Translate a host mode (apply_mode argument) into a packet state, or nil when the mode is not a
-- hardware mode of this keyboard (software effects, direct).
-- random_colors: device setting; applies to modes that support the random colouring.
function R.state_for(mode, effects_by_id, random_colors)
	if mode.mode == "off" then
		return { mode = 0x00, speed = 0, brightness = 0, option = 0, dazzle = R.DAZZLE_SINGLE, r = 0, g = 0, b = 0 }
	elseif mode.mode == "static" then
		local c = mode.color or {}
		return {
			mode = 0x01, speed = 0, brightness = R.BRIGHTNESS_MAX, option = 0, dazzle = R.DAZZLE_SINGLE,
			r = byte(c.r), g = byte(c.g), b = byte(c.b),
		}
	elseif mode.mode == "effect" then
		local e = effects_by_id[mode.effect]
		if e == nil then
			return nil
		end
		local p = mode.params or {}
		local spec = e.spec
		local r, g, b = 0, 0, 0
		if spec.colors > 0 then
			-- No palette given ("effect default"): white, black would look like "off".
			local c = p.colors and p.colors[1]
			if c ~= nil then
				r, g, b = byte(c.r), byte(c.g), byte(c.b)
			else
				r, g, b = 255, 255, 255
			end
		end
		local speed = 0
		if spec.speed ~= nil then
			speed = R.scale(p.speed, spec.speed) or math.min(R.SPEED_DEFAULT, spec.speed)
		end
		local brightness = R.scale(p.brightness, R.BRIGHTNESS_MAX) or R.BRIGHTNESS_DEFAULT
		local dazzle = R.DAZZLE_SINGLE
		if spec.random and random_colors then
			dazzle = R.DAZZLE_RANDOM
		end
		return { mode = spec.mode, speed = speed, brightness = brightness, option = e.option, dazzle = dazzle, r = r, g = g, b = b }
	end
	return nil
end

function R.same_state(a, b)
	return a ~= nil and b ~= nil and a.mode == b.mode and a.speed == b.speed and a.brightness == b.brightness
		and a.option == b.option and a.dazzle == b.dazzle and a.r == b.r and a.g == b.g and a.b == b.b
end

return R
