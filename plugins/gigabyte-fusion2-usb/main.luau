-- zerorgb plugin for Gigabyte RGB Fusion 2 USB mainboard lighting (ITE IT8297 / IT5702).
-- Protocol ported from OpenRGB (Controllers/GigabyteRGBFusion2USBController, GPL-2.0-or-later),
-- commit 672e0667. Function names in the comments refer to that code. See README.md and NOTICE.

local M = {}

------------------------------------------------------------------------------------------
-- Configuration
------------------------------------------------------------------------------------------

-- The controller only stores a coarse LED-count class per header (32/64/256/512/1024), so the
-- user tells us the real count. Default and maximum as in OpenRGB (RGBFUSION2_DLED_LEDS_MAX).
local DEFAULT_DLED_LEDS = 60
local MAX_DLED_LEDS = 1024

-- Hardware effect handed back on shutdown to a header that was streaming and never got a
-- hardware mode in this session.
local FALLBACK_EFFECT = { effect = 4, speed9 = 4, brightness = 255, r = 0, g = 0, b = 0 } -- Color Cycle

------------------------------------------------------------------------------------------
-- Protocol constants
------------------------------------------------------------------------------------------

-- Every packet is a 64-byte feature report with report id 0xCC (SendPacket).
local REPORT_ID = 0xCC
local PACKET_LEN = 64

local CMD_APPLY = 0x28 -- ApplyEffect
local CMD_BEAT = 0x31 -- EnableBeat
local CMD_STRIP_BUILTIN = 0x32 -- SetStripBuiltinEffectState: bit set = header streams (direct)
local CMD_LED_COUNT = 0x34 -- SetLedCount
local CMD_LAMP_ARRAY = 0x48 -- EnableLampArray
local CMD_INFO = 0x60 -- RefreshHardwareInfo
-- Deliberately never sent: 0x33 (calibration write), 0x47 (persistent lighting) and 0x5E (save
-- to flash). This plugin never changes what the board shows after a reboot.

local EFFECT_STATIC = 1
local EFFECT_PULSE = 2
local EFFECT_BLINKING = 3
local EFFECT_COLORCYCLE = 4
local EFFECT_RANDOM = 8
local EFFECT_DFLASH = 15

-- Hardware effects of the IT8297 layouts (layout id mask 0x5F: breathing, colour cycle, flash,
-- random, double flash). The wave modes need the whole device and other layouts; not exposed.
local HW_EFFECTS = {
	{ id = "hw:breathing", name = "Breathing", effect = EFFECT_PULSE, colors = 1, speed = true },
	{ id = "hw:flashing", name = "Flashing", effect = EFFECT_BLINKING, colors = 1, speed = true },
	{ id = "hw:double_flash", name = "Double Flash", effect = EFFECT_DFLASH, colors = 1, speed = true },
	{ id = "hw:color_cycle", name = "Color Cycle", effect = EFFECT_COLORCYCLE, colors = 0, speed = true },
	{ id = "hw:random", name = "Random", effect = EFFECT_RANDOM, colors = 0, speed = false },
}

local HW_BY_ID = {}
for _, e in ipairs(HW_EFFECTS) do
	HW_BY_ID[e.id] = e
end

-- Addressable headers. `led` = effect-register index (HDR_D_LED1/2), `argb` = direct-mode
-- header byte (HDR_D_LED1/2_ARGB), `mask` = bit in CMD_STRIP_BUILTIN, `cal` = offset of the
-- header's colour-order calibration in the info report (cal_strip0/1).
local HEADERS = {
	{ id = "dled1", name = "D_LED1", led = 5, argb = 0x58, mask = 0x01, cal = 44 },
	{ id = "dled2", name = "D_LED2", led = 6, argb = 0x59, mask = 0x02, cal = 48 },
}

-- Single-colour LEDs. OpenRGB picks the layout by the DMI board name, which a plugin cannot
-- read, so the user picks it with the `layout` setting. Zone ids follow the register index
-- (`led<index + 1>`), so they stay the same across layouts.
local LAYOUTS = {
	generic = {
		name = "Generic IT8297 / IT5702",
		singles = {
			{ led = 0, name = "LED 1" },
			{ led = 1, name = "LED 2" },
			{ led = 2, name = "LED 3" },
			{ led = 3, name = "LED 4" },
			{ led = 4, name = "LED 5" },
			{ led = 7, name = "LED 8" },
		},
	},
	x570_aorus_elite = {
		name = "X570 AORUS ELITE / ELITE WIFI / PRO",
		singles = {
			{ led = 0, name = "I/O Cover" },
			{ led = 1, name = "LED_CPU" },
			{ led = 3, name = "PCI-E Accent" },
			{ led = 4, name = "LED_C1/LED_C2" },
		},
	},
}
local LAYOUT_ORDER = { "generic", "x570_aorus_elite" }

-- Byte order names: the letters give the order of the bytes on the wire.
local ORDERS = { "RGB", "GRB", "BGR", "BRG", "GBR", "RBG" }

------------------------------------------------------------------------------------------
-- State (one Luau VM per device)
------------------------------------------------------------------------------------------

-- zone id -> { kind = "single" | "header", led, name, ... }
-- header zones also: leds, argb, mask, bo_r, bo_g, bo_b,
--   direct = true while the header streams, last = last hardware effect applied
local zones = {}
local zone_order = {}

local info = nil -- parsed info report
local disabled = -1 -- current CMD_STRIP_BUILTIN mask, -1 = unknown (nothing sent yet)
local pending = 0 -- effect registers written since the last apply (effect_zone_mask)

local packet = buffer.create(PACKET_LEN)

------------------------------------------------------------------------------------------
-- Helpers
------------------------------------------------------------------------------------------

local function clear_packet()
	buffer.fill(packet, 0, 0)
	buffer.writeu8(packet, 0, REPORT_ID)
end

local function send_cc(dev, a, b, c)
	clear_packet()
	buffer.writeu8(packet, 1, a)
	buffer.writeu8(packet, 2, b or 0)
	buffer.writeu8(packet, 3, c or 0)
	dev:send_feature(packet)
end

local function clamp(v, lo, hi)
	return math.max(lo, math.min(hi, v))
end

-- zerorgb speed 0..100 (100 = fastest) -> Gigabyte speed 9 (slowest) .. 0 (fastest).
local function speed9_of(params)
	local s = params and params.speed
	if type(s) ~= "number" then
		s = 50
	end
	return clamp(math.floor((100 - clamp(s, 0, 100)) * 9 / 100 + 0.5), 0, 9)
end

-- zerorgb brightness 0..100 -> device max_brightness. Breathing tops out at 100 on this
-- controller (OpenRGB: "Set 100 max due to controller quirks").
local function brightness_of(params, effect)
	local b = params and params.brightness
	if type(b) ~= "number" then
		b = 100
	end
	b = clamp(b, 0, 100)
	if effect == EFFECT_PULSE then
		return math.floor(b + 0.5)
	end
	return math.floor(b * 255 / 100 + 0.5)
end

local function color_of(c)
	if c == nil then
		return 255, 255, 255
	end
	return c.r or 0, c.g or 0, c.b or 0
end

local function cstring(r, first, last)
	local out = {}
	for i = first, math.min(last, buffer.len(r) - 1) do
		local b = buffer.readu8(r, i)
		if b == 0 then
			break
		end
		out[#out + 1] = string.char(b)
	end
	return table.concat(out)
end

-- Colour-order calibration word (DecodeCalibrationBuffer): bytes 0/1/2 hold the wire offset of
-- blue/green/red. Returns the offsets, or nil when the word is unset or malformed.
local function decode_cal(v)
	local bo_b = bit32.band(v, 0xFF)
	local bo_g = bit32.band(bit32.rshift(v, 8), 0xFF)
	local bo_r = bit32.band(bit32.rshift(v, 16), 0xFF)
	local res = bit32.rshift(v, 24)
	if v == 0 or res ~= 0 or bo_r > 2 or bo_g > 2 or bo_b > 2 then
		return nil
	end
	if bo_r == bo_g or bo_r == bo_b or bo_g == bo_b then
		return nil
	end
	return bo_r, bo_g, bo_b
end

local function offsets_of_order(name)
	return string.find(name, "R", 1, true) - 1, string.find(name, "G", 1, true) - 1, string.find(name, "B", 1, true) - 1
end

-- LedCountToEnum
local function count_class(n)
	if n <= 32 then
		return 0
	elseif n <= 64 then
		return 1
	elseif n <= 256 then
		return 2
	elseif n <= 512 then
		return 3
	end
	return 4
end

-- LedCountFromEnum: anything above 4 reads as the 1024 class.
local function class_of_nibble(v)
	v = bit32.band(v, 0x0F)
	if v > 4 then
		return 4
	end
	return v
end

-- SetStripBuiltinEffectState: enable = the header runs hardware effects, disable = it streams.
local function set_builtin(dev, mask, enable)
	local base = disabled < 0 and 0 or disabled
	local new
	if enable then
		new = bit32.band(base, bit32.bnot(mask))
	else
		new = bit32.bor(base, mask)
	end
	if disabled >= 0 and new == disabled then
		return
	end
	disabled = new
	send_cc(dev, CMD_STRIP_BUILTIN, new)
	zrgb.sleep(50)
end

-- SetLEDEffect: one effect register (header 0x20 + index, zone bit 1 << index).
local function send_effect(dev, led, effect, speed9, brightness, r, g, b)
	clear_packet()
	buffer.writeu8(packet, 1, 0x20 + led)
	buffer.writeu32(packet, 2, bit32.lshift(1, led)) -- zone0
	buffer.writeu8(packet, 11, effect)
	buffer.writeu8(packet, 12, brightness) -- max_brightness
	buffer.writeu8(packet, 13, 0) -- min_brightness
	buffer.writeu8(packet, 14, b) -- color0, 0x00RRGGBB little endian
	buffer.writeu8(packet, 15, g)
	buffer.writeu8(packet, 16, r)
	local p0, p1, p2 = 0, 0, 0
	if effect == EFFECT_PULSE then
		p0 = speed9 <= 6 and (400 + speed9 * 100) or (1000 + (speed9 - 6) * 200)
		p1 = p0
		p2 = 200
	elseif effect == EFFECT_BLINKING or effect == EFFECT_DFLASH then
		if effect == EFFECT_DFLASH then
			buffer.writeu8(packet, 11, EFFECT_BLINKING)
			buffer.writeu8(packet, 31, 1) -- effect_param1
			buffer.writeu8(packet, 32, 2) -- effect_param2: flashes per period
		end
		p0 = 100
		p1 = 100
		p2 = speed9 * 200 + 700
	elseif effect == EFFECT_COLORCYCLE then
		p0 = speed9 * 100 + 300 + (speed9 > 8 and 1300 * (speed9 - 8) or 0)
		p1 = p0 - 200
		buffer.writeu8(packet, 30, 7) -- effect_param0: colours to cycle through
	elseif effect == EFFECT_RANDOM then
		p0 = 100
		buffer.writeu8(packet, 30, 1)
		buffer.writeu8(packet, 31, 5)
	end
	buffer.writeu16(packet, 22, p0)
	buffer.writeu16(packet, 24, p1)
	buffer.writeu16(packet, 26, p2)
	dev:send_feature(packet)
	pending = bit32.bor(pending, bit32.lshift(1, led))
end

-- ApplyEffect: latch the effect registers written since the last apply.
local function apply(dev)
	if pending == 0 then
		return
	end
	clear_packet()
	buffer.writeu8(packet, 1, CMD_APPLY)
	buffer.writeu32(packet, 2, pending)
	dev:send_feature(packet)
	pending = 0
end

-- Translate a zerorgb mode to an effect register write. Returns the effect record or nil for
-- a software effect.
local function effect_of(mode)
	if mode.mode == "off" then
		return { effect = EFFECT_STATIC, speed9 = 0, brightness = 255, r = 0, g = 0, b = 0 }
	elseif mode.mode == "static" then
		local r, g, b = color_of(mode.color)
		return { effect = EFFECT_STATIC, speed9 = 0, brightness = 255, r = r, g = g, b = b }
	elseif mode.mode == "effect" then
		local e = HW_BY_ID[mode.effect]
		if e == nil then
			return nil
		end
		local r, g, b = 0, 0, 0
		if e.colors > 0 then
			local colors = mode.params and mode.params.colors
			r, g, b = color_of(colors and colors[1])
		end
		return {
			effect = e.effect,
			speed9 = speed9_of(mode.params),
			brightness = brightness_of(mode.params, e.effect),
			r = r,
			g = g,
			b = b,
		}
	end
	return nil
end

------------------------------------------------------------------------------------------
-- Module
------------------------------------------------------------------------------------------

function M.probe(dev, _companions, settings)
	settings = settings or {}

	-- RefreshHardwareInfo: request the info report, then read it back.
	local ok = pcall(send_cc, dev, CMD_INFO, 0)
	if not ok then
		return nil
	end
	local ok2, r = pcall(dev.get_feature, dev, REPORT_ID, PACKET_LEN)
	if not ok2 or r == nil or buffer.len(r) < PACKET_LEN then
		return nil
	end

	local fw = buffer.readu32(r, 4)
	info = {
		product = buffer.readu8(r, 1),
		device_num = buffer.readu8(r, 2),
		strip_detect = buffer.readu8(r, 3),
		fw = string.format(
			"%d.%d.%d.%d",
			bit32.band(fw, 0xFF),
			bit32.band(bit32.rshift(fw, 8), 0xFF),
			bit32.band(bit32.rshift(fw, 16), 0xFF),
			bit32.rshift(fw, 24)
		),
		counts = { buffer.readu8(r, 8), buffer.readu8(r, 9), buffer.readu8(r, 10) },
		support = buffer.readu8(r, 11),
		name = cstring(r, 12, 39),
	}

	-- The second MCU of dual-controller boards (device_num 1) has a different, unknown layout.
	if info.device_num ~= 0 then
		zrgb.log(string.format("declining controller with device_num=%d (not supported)", info.device_num))
		return nil
	end

	local layout_key = settings.layout
	if type(layout_key) ~= "string" or LAYOUTS[layout_key] == nil then
		layout_key = "generic"
	end
	local layout = LAYOUTS[layout_key]

	local effects_decl = {}
	for _, e in ipairs(HW_EFFECTS) do
		effects_decl[#effects_decl + 1] = { id = e.id, name = e.name, colors = e.colors, speed = e.speed }
	end

	zones = {}
	zone_order = {}
	local descr_zones = {}

	local order_options = { { value = "auto", name = "Auto (from the board)" } }
	for _, o in ipairs(ORDERS) do
		order_options[#order_options + 1] = { value = o, name = o }
	end
	local layout_options = {}
	for _, k in ipairs(LAYOUT_ORDER) do
		layout_options[#layout_options + 1] = { value = k, name = LAYOUTS[k].name }
	end
	local settings_decl = {
		{
			key = "layout",
			name = "Board layout",
			description = "Names and number of the on-board LEDs. The board model cannot be read over USB.",
			type = "choice",
			default = "generic",
			options = layout_options,
		},
	}

	for i, h in ipairs(HEADERS) do
		local key = h.id .. "_leds"
		local okey = h.id .. "_order"
		settings_decl[#settings_decl + 1] = {
			key = key,
			name = h.name .. " LED count",
			description = "Number of LEDs plugged into " .. h.name .. " (the board cannot detect it).",
			type = "int",
			min = 1,
			max = MAX_DLED_LEDS,
			default = DEFAULT_DLED_LEDS,
		}
		settings_decl[#settings_decl + 1] = {
			key = okey,
			name = h.name .. " colour order",
			description = "Change this only if red and green (or blue) come out swapped.",
			type = "choice",
			default = "auto",
			options = order_options,
		}

		local leds = settings[key]
		if type(leds) ~= "number" then
			leds = DEFAULT_DLED_LEDS
		end
		leds = clamp(math.floor(leds), 1, MAX_DLED_LEDS)

		local bo_r, bo_g, bo_b
		local order = settings[okey]
		if type(order) == "string" and table.find(ORDERS, order) then
			bo_r, bo_g, bo_b = offsets_of_order(order)
		else
			bo_r, bo_g, bo_b = decode_cal(buffer.readu32(r, h.cal))
			if bo_r == nil then
				-- Unset or malformed calibration: send plain R, G, B.
				bo_r, bo_g, bo_b = 0, 1, 2
			end
		end

		local z = {
			kind = "header",
			index = i,
			led = h.led,
			argb = h.argb,
			mask = h.mask,
			leds = leds,
			bo_r = bo_r,
			bo_g = bo_g,
			bo_b = bo_b,
			direct = false,
		}
		zones[h.id] = z
		zone_order[#zone_order + 1] = h.id
		descr_zones[#descr_zones + 1] = {
			id = h.id,
			name = h.name,
			leds = leds,
			kind = "linear",
			hardware_effects = effects_decl,
		}
	end

	for _, s in ipairs(layout.singles) do
		local id = "led" .. (s.led + 1)
		zones[id] = { kind = "single", led = s.led }
		zone_order[#zone_order + 1] = id
		descr_zones[#descr_zones + 1] = {
			id = id,
			name = s.name,
			leds = 1,
			kind = "single",
			hardware_effects = effects_decl,
		}
	end

	zrgb.log(string.format(
		"pid=0x%04X name=%q fw=%s support=0x%02X strip_detect=%d layout=%s",
		dev.pid, info.name, info.fw, info.support, info.strip_detect, layout_key
	))

	return {
		name = "Gigabyte RGB Fusion 2" .. (info.name ~= "" and (" (" .. info.name .. ")") or ""),
		vendor = "Gigabyte",
		device_type = "motherboard",
		max_fps = 30,
		zones = descr_zones,
		settings = settings_decl,
	}
end

-- Mirrors the OpenRGB controller constructor and the first SetupZones.
function M.init(dev)
	if bit32.band(info.support, 0x02) ~= 0 then
		send_cc(dev, CMD_LAMP_ARRAY, 0) -- leave Windows Dynamic Lighting (LampArray) mode
	end

	-- ResetController: clear the eight effect registers, then fast-apply all of them.
	for reg = 0x20, 0x27 do
		send_cc(dev, reg, 0, 0)
	end
	send_cc(dev, CMD_APPLY, 0xFF, 0x00)
	pending = 0

	send_cc(dev, CMD_BEAT, 0) -- hardware audio-sync mode off

	-- SetLedCount: only when the classes differ from what the board reported. Headers 3-6 do
	-- not exist on these controllers and are sent as class 0, like OpenRGB does.
	local want = { count_class(zones.dled1.leds), count_class(zones.dled2.leds), 0, 0, 0, 0 }
	local have = {}
	for i = 1, 3 do
		local v = info.counts[i]
		have[2 * i - 1] = class_of_nibble(v)
		have[2 * i] = class_of_nibble(bit32.rshift(v, 4))
	end
	local changed = false
	for i = 1, 6 do
		if want[i] ~= have[i] then
			changed = true
		end
	end
	if changed then
		send_cc(
			dev,
			CMD_LED_COUNT,
			bit32.bor(bit32.lshift(want[2], 4), want[1]),
			bit32.bor(bit32.lshift(want[4], 4), want[3]),
			bit32.bor(bit32.lshift(want[6], 4), want[5])
		)
	end

	-- Both headers start in streaming mode; apply_mode switches a header back as needed.
	set_builtin(dev, 0x03, false)
	for _, id in ipairs(zone_order) do
		local z = zones[id]
		if z.kind == "header" then
			z.direct = true
		end
	end
end

function M.apply_mode(dev, zone_id, mode)
	local z = zones[zone_id]
	if z == nil then
		return false
	end
	local e = effect_of(mode)
	if e == nil then
		return false -- software effect: rendered by the host through render()
	end
	if z.kind == "header" then
		set_builtin(dev, z.mask, true)
		z.direct = false
		z.last = e
	end
	z.sent = nil -- the register now holds a mode, not a rendered colour
	send_effect(dev, z.led, e.effect, e.speed9, e.brightness, e.r, e.g, e.b)
	apply(dev)
	return true
end

-- SetStripColors: 19 LEDs per packet, byte offset and byte count in the header.
local LEDS_PER_PACKET = 19

local function render_header(dev, z, colors)
	if not z.direct then
		set_builtin(dev, z.mask, false)
		z.direct = true
	end
	local n = z.leds
	local bo_r, bo_g, bo_b = z.bo_r, z.bo_g, z.bo_b
	for start = 0, n - 1, LEDS_PER_PACKET do
		local count = math.min(LEDS_PER_PACKET, n - start)
		clear_packet()
		buffer.writeu8(packet, 1, z.argb)
		buffer.writeu16(packet, 2, start * 3) -- boffset (bytes)
		buffer.writeu8(packet, 4, count * 3) -- bcount (bytes)
		for i = 0, count - 1 do
			local src = (start + i) * 3
			local dst = 5 + i * 3
			buffer.writeu8(packet, dst + bo_r, buffer.readu8(colors, src))
			buffer.writeu8(packet, dst + bo_g, buffer.readu8(colors, src + 1))
			buffer.writeu8(packet, dst + bo_b, buffer.readu8(colors, src + 2))
		end
		dev:send_feature(packet)
	end
end

function M.render(dev, frame)
	for _, id in ipairs(zone_order) do
		local colors = frame[id]
		if colors then
			local z = zones[id]
			if z.kind == "header" then
				render_header(dev, z, colors)
			else
				-- Single LEDs have no direct register: a static effect, only when the colour
				-- changed (each register write plus the apply costs a feature report).
				local c = bit32.bor(
					bit32.lshift(buffer.readu8(colors, 0), 16),
					bit32.lshift(buffer.readu8(colors, 1), 8),
					buffer.readu8(colors, 2)
				)
				if z.sent ~= c then
					send_effect(
						dev,
						z.led,
						EFFECT_STATIC,
						0,
						255,
						buffer.readu8(colors, 0),
						buffer.readu8(colors, 1),
						buffer.readu8(colors, 2)
					)
					z.sent = c
				end
			end
		end
	end
	apply(dev)
end

-- A header left streaming freezes on its last frame. Hand it back to its last hardware mode
-- (or Color Cycle). Single LEDs already run a static effect. Nothing is saved to flash.
function M.shutdown(dev)
	for _, id in ipairs(zone_order) do
		local z = zones[id]
		if z.kind == "header" and z.direct then
			local e = z.last or FALLBACK_EFFECT
			set_builtin(dev, z.mask, true)
			z.direct = false
			send_effect(dev, z.led, e.effect, e.speed9, e.brightness, e.r, e.g, e.b)
		end
	end
	apply(dev)
end

return M
