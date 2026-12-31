-- zerorgb plugin for MSI Mystic Light USB motherboard lighting controllers (185-byte variant).
-- Protocol notes: docs/protocols/msi-mysticlight-usb.md (section numbers in comments refer to it).
-- Knowledge source: OpenRGB (GPL-2.0-or-later), see NOTICE. The code is a reimplementation.

local M = {}

------------------------------------------------------------------------------------------
-- Protocol constants
------------------------------------------------------------------------------------------

local REPORT_ID = 0x52 -- config feature report (spec 2)
local CONFIG_LEN = 185 -- report id + 184 bytes
local READ_LEN = 200 -- the device answers with its own length, detection uses this (spec 2.1)
local SAVE_OFF = 184 -- "save to flash" byte, always 0 unless the user opted in (spec 5)

local DIRECT_ID = 0x53 -- per-LED feature report (spec 6)
local DIRECT_LEN = 725 -- 5 header bytes + 240 * RGB
local DIRECT_LEDS = 240
local SYNC_RAINBOW_LEDS = 40 -- LEDs per JRAINBOW header in the synchronised per-LED layout

-- Zone offsets inside the config report (spec 3). ZoneData is 10 bytes, JRAINBOW zones 11.
local Z_JRGB1 = 1
local Z_PIPE1 = 11
local Z_PIPE2 = 21
local Z_JRAINBOW1 = 31
local Z_JRAINBOW2 = 42
local Z_CORSAIR = 53
local Z_OUTERLL = 64
local Z_ONBOARD0 = 74 -- on-board zones 0..9 follow every 10 bytes, up to 164
local Z_JRGB2 = 174

-- Field offsets inside a zone.
local F_EFFECT = 0
local F_COLOR = 1 -- R, G, B
local F_SPEED_BRIGHT = 4 -- bits 0-1 speed, bits 2-6 brightness, bit 7 sync-with-JRGB
local F_COLOR2 = 5
local F_FLAGS = 8 -- bit 7: use the custom colour (0 = random / rainbow colours)
local F_PADDING = 9

local MODE_STATIC = 1
local MODE_LIGHTNING = 5
local MODE_DIRECT = 0x25

local FLAG_CUSTOM_COLOR = 0x80
local FLAG_SYNC_ONBOARD = 0x01
local FLAG_SYNC_PIPES = 0x30
local SB_SYNC_JRGB = 0x80

-- Hardware effects (spec 4). kind: "custom" = always the user colour, "random" = the device
-- picks the colours (no palette), "common" = user colour when a palette colour is given,
-- random colours otherwise.
local HW_EFFECTS = {
	{ id = "hw:breathing", name = "Breathing", mode = 2, kind = "custom" },
	{ id = "hw:flashing", name = "Flashing", mode = 3, kind = "common" },
	{ id = "hw:double_flashing", name = "Double Flashing", mode = 4, kind = "common" },
	{ id = "hw:lightning", name = "Lightning", mode = 5, kind = "custom" },
	{ id = "hw:meteor", name = "Meteor", mode = 7, kind = "common" },
	{ id = "hw:color_ring", name = "Color Ring", mode = 15, kind = "random" },
	{ id = "hw:planetary", name = "Planetary", mode = 16, kind = "random" },
	{ id = "hw:double_meteor", name = "Double Meteor", mode = 17, kind = "random" },
	{ id = "hw:energy", name = "Energy", mode = 18, kind = "random" },
	{ id = "hw:blink", name = "Blink", mode = 19, kind = "common" },
	{ id = "hw:clock", name = "Clock", mode = 20, kind = "two" },
	{ id = "hw:color_pulse", name = "Color Pulse", mode = 21, kind = "common" },
	{ id = "hw:color_shift", name = "Color Shift", mode = 22, kind = "two" },
	{ id = "hw:color_wave", name = "Color Wave", mode = 23, kind = "common" },
	{ id = "hw:marquee", name = "Marquee", mode = 24, kind = "custom" },
	{ id = "hw:rainbow_wave", name = "Rainbow Wave", mode = 26, kind = "random" },
	{ id = "hw:visor", name = "Visor", mode = 27, kind = "common" },
	{ id = "hw:rainbow_flashing", name = "Rainbow Flashing", mode = 29, kind = "random" },
	{ id = "hw:color_ring_double_flashing", name = "Color Ring Double Flashing", mode = 35, kind = "random" },
	{ id = "hw:stack", name = "Stack", mode = 36, kind = "common" },
	{ id = "hw:fire", name = "Fire", mode = 38, kind = "two" },
}

local HW_BY_ID = {}
for _, e in ipairs(HW_EFFECTS) do
	HW_BY_ID[e.id] = e
end

-- Boards (spec 7). Only boards whose OpenRGB table entry uses the zone set
-- {JRGB1, JRAINBOW1, JRAINBOW2} or {JRGB1, JRGB2, JRAINBOW1, JRAINBOW2} without on-board LEDs
-- are listed; that is what this plugin implements. pipe1/pipe2/jrgbs size the reserved slots
-- of the per-LED layout, jrgb2 adds the JRGB2 header.
local BOARDS = {
	[0x7D42] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, name = "MAG B660 MORTAR WIFI DDR4" },
	[0x7D43] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, name = "PRO B660M-A WIFI DDR4" },
	[0x7D46] = { pipe1 = 1, pipe2 = 1, jrgbs = 0, name = "PRO H610M-G DDR4" },
	[0x7D59] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, name = "PRO B660-A DDR4" },
	[0x7D67] = { pipe1 = 0, pipe2 = 0, jrgbs = 1, name = "PRO X670-P WIFI" },
	[0x7D90] = { pipe1 = 0, pipe2 = 0, jrgbs = 1, name = "B760M BOMBER DDR4" },
	[0x7D75] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "MAG B650 TOMAHAWK WIFI" },
	[0x7D76] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "MAG B650M MORTAR WIFI" },
	[0x7D77] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "PRO B650M-A WIFI" },
	[0x7D78] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "PRO B650-P WIFI" },
	[0x7D96] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "MAG B760 TOMAHAWK WIFI DDR5" },
	[0x7E12] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "MAG X670E TOMAHAWK WIFI" },
	[0x0076] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "MAG X670E TOMAHAWK WIFI" },
	[0x7E16] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "X670E GAMING PLUS WIFI" },
	[0x7E24] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "B650M GAMING PLUS WIFI" },
	[0x7E26] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "B650 GAMING PLUS WIFI" },
	[0x7E27] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "PRO B650M-P" },
	[0x7E30] = { pipe1 = 0, pipe2 = 0, jrgbs = 2, jrgb2 = true, name = "B650M GAMING WIFI" },
}

local MAX_RAINBOW_LEDS = SYNC_RAINBOW_LEDS

------------------------------------------------------------------------------------------
-- State (one Luau VM per device)
------------------------------------------------------------------------------------------

local board = nil
local zones = {} -- id -> { id, off, leds, direct_base (LED index in the per-LED layout) or nil, last }
local zone_order = {}
local snapshot = buffer.create(CONFIG_LEN) -- last configuration known to be on the device
local have_snapshot = false
local direct_active = false
local direct_buf = buffer.create(DIRECT_LEN)
local save_on_shutdown = false

------------------------------------------------------------------------------------------
-- Helpers
------------------------------------------------------------------------------------------

local function u8(b, o)
	return buffer.readu8(b, o)
end

local function w8(b, o, v)
	buffer.writeu8(b, o, v)
end

-- Spec 2.1: read the whole configuration report. Returns a 185 byte buffer or nil.
local function read_config(dev)
	local r = dev:get_feature(REPORT_ID, READ_LEN)
	local n = buffer.len(r)
	if n < CONFIG_LEN or n > CONFIG_LEN + 1 or u8(r, 0) ~= REPORT_ID then
		return nil, n
	end
	local out = buffer.create(CONFIG_LEN)
	buffer.copy(out, 0, r, 0, CONFIG_LEN)
	return out, n
end

local function send_config(dev, cfg, save)
	w8(cfg, 0, REPORT_ID)
	w8(cfg, SAVE_OFF, save and 1 or 0)
	dev:send_feature(cfg)
	w8(cfg, SAVE_OFF, 0)
end

local function clamp(v, lo, hi)
	if v < lo then
		return lo
	elseif v > hi then
		return hi
	end
	return v
end

local function color_of(c)
	if c == nil then
		return 255, 255, 255
	end
	return c.r or 0, c.g or 0, c.b or 0
end

-- 0..100 -> 0 (low) / 1 (medium) / 2 (high), spec 4.2.
local function speed_level(p)
	local s = clamp(p and p.speed or 50, 0, 100)
	if s < 34 then
		return 0
	elseif s < 67 then
		return 1
	end
	return 2
end

-- 0..100 -> 0..10 (spec 4.2).
local function brightness_level(p)
	local b = clamp(p and p.brightness or 100, 0, 100)
	return math.floor(b / 10 + 0.5)
end

-- Mirrors what the vendor software does for a zone change (spec 4.3): write effect, speed,
-- brightness, colour flag and both colours of the zone, copy JRGB changes to the on-board
-- zone (these boards have no on-board LEDs) and set the sync flags of that zone.
local function set_zone(cfg, z, mode, speed, bright, custom, r, g, b, c2)
	local o = z.off
	w8(cfg, o + F_EFFECT, mode)
	w8(cfg, o + F_SPEED_BRIGHT, bit32.bor(bit32.band(bit32.lshift(bright, 2), 0x7C), bit32.band(speed, 0x03)))
	local flags = u8(cfg, o + F_FLAGS)
	if custom then
		flags = bit32.bor(flags, FLAG_CUSTOM_COLOR)
	else
		flags = bit32.band(flags, 0x7F)
	end
	w8(cfg, o + F_FLAGS, flags)
	w8(cfg, o + F_PADDING, 0)
	for k, v in ipairs({ r, g, b }) do
		w8(cfg, o + F_COLOR + k - 1, v)
		w8(cfg, o + F_COLOR2 + k - 1, c2 and c2[k] or v)
	end

	local ob = Z_ONBOARD0
	if z.off == Z_JRGB1 or z.off == Z_JRGB2 then
		-- no on-board LEDs: the on-board zone follows JRGB
		w8(cfg, ob + F_EFFECT, mode)
		-- the on-board zone is the sync master and drives speed/brightness too (on MS-7D46 the
		-- JRGB1 speed bits alone had no visible effect): copy bits 0-6, keep its bit 7
		w8(cfg, ob + F_SPEED_BRIGHT, bit32.bor(bit32.band(u8(cfg, ob + F_SPEED_BRIGHT), 0x80),
			bit32.band(u8(cfg, o + F_SPEED_BRIGHT), 0x7F)))
		w8(cfg, ob + F_FLAGS, bit32.bor(u8(cfg, ob + F_FLAGS), FLAG_SYNC_ONBOARD))
		w8(cfg, ob + F_PADDING, 0)
		for k, v in ipairs({ r, g, b }) do
			w8(cfg, ob + F_COLOR + k - 1, v)
			w8(cfg, ob + F_COLOR2 + k - 1, c2 and c2[k] or v)
		end
	end
	if mode > MODE_LIGHTNING then
		w8(cfg, ob + F_SPEED_BRIGHT, bit32.bor(u8(cfg, ob + F_SPEED_BRIGHT), SB_SYNC_JRGB))
		w8(cfg, ob + F_FLAGS, bit32.bor(u8(cfg, ob + F_FLAGS), FLAG_SYNC_PIPES))
	else
		w8(cfg, ob + F_SPEED_BRIGHT, bit32.band(u8(cfg, ob + F_SPEED_BRIGHT), 0x7F))
		w8(cfg, ob + F_FLAGS, bit32.band(u8(cfg, ob + F_FLAGS), 0xCF))
	end
end

-- Spec 6.1: the message that switches the controller to the synchronised per-LED layout.
-- Constants are those the vendor protocol uses; the JRGB zones are taken from the current
-- configuration when the board has no JRGB slot in the per-LED layout (so they keep their
-- colour while a JRAINBOW header streams).
local function build_enable_message()
	local m = buffer.create(CONFIG_LEN)
	w8(m, 0, REPORT_ID)
	local function zone(off, sb, cf)
		w8(m, off + F_EFFECT, MODE_STATIC)
		w8(m, off + F_SPEED_BRIGHT, sb)
		w8(m, off + F_FLAGS, cf)
	end
	zone(Z_JRGB1, 0x08, 0x80)
	zone(Z_PIPE1, 0x2A, 0x80)
	zone(Z_PIPE2, 0x2A, 0x80)
	zone(Z_JRAINBOW1, 0x29, 0x80)
	w8(m, Z_JRAINBOW1 + 10, SYNC_RAINBOW_LEDS)
	zone(Z_JRAINBOW2, 0x29, 0x80)
	w8(m, Z_JRAINBOW2 + 10, SYNC_RAINBOW_LEDS)
	-- JCORSAIR zone has its own layout: effect, colour, fan flags, quantity, padding[4], led count
	w8(m, Z_CORSAIR + F_EFFECT, MODE_STATIC)
	w8(m, Z_CORSAIR + 4, 0x29)
	w8(m, Z_CORSAIR + 8, 0x82)
	w8(m, Z_CORSAIR + 10, 120)
	zone(Z_OUTERLL, 0x28, 0x80)
	-- on-board zone 0 is the sync master: effect 0x25, all sync bits set
	w8(m, Z_ONBOARD0 + F_EFFECT, MODE_DIRECT)
	w8(m, Z_ONBOARD0 + F_SPEED_BRIGHT, 0xA9)
	w8(m, Z_ONBOARD0 + F_FLAGS, 0xBF)
	for i = 1, 9 do
		zone(Z_ONBOARD0 + 10 * i, 0x28, 0x80)
	end
	zone(Z_JRGB2, 0x2A, 0x80)
	if board.jrgbs == 0 and have_snapshot then
		buffer.copy(m, Z_JRGB1, snapshot, Z_JRGB1, 10)
	end
	return m
end

-- Fill the per-LED slots of a zone with one colour: all of its LEDs when it streams, otherwise
-- every slot the header owns in the layout (1 for JRGB, 40 for JRAINBOW).
local function fill_slots(z, r, g, b)
	local n = z.leds > 1 and z.leds or z.direct_count
	for k = 0, n - 1 do
		local o = 5 + 3 * (z.direct_base + k)
		w8(direct_buf, o, r)
		w8(direct_buf, o + 1, g)
		w8(direct_buf, o + 2, b)
	end
end

local function enter_direct(dev)
	if direct_active then
		return
	end
	dev:send_feature(build_enable_message())
	direct_active = true
	-- Headers that do not stream keep the colour of the last configuration: the layout has a
	-- slot for them and would otherwise show black (spec 6.2).
	for _, id in ipairs(zone_order) do
		local z = zones[id]
		if z.direct_base ~= nil and z.leds == 1 then
			local o = z.off + F_COLOR
			fill_slots(z, u8(snapshot, o), u8(snapshot, o + 1), u8(snapshot, o + 2))
		end
	end
end

local function send_direct(dev)
	w8(direct_buf, 0, DIRECT_ID)
	w8(direct_buf, 1, 0x25)
	w8(direct_buf, 2, 0x06)
	w8(direct_buf, 3, 0)
	w8(direct_buf, 4, 0)
	dev:send_feature(direct_buf)
end

-- Write a hardware mode for one zone. Starts from the last known configuration (the device
-- state while streaming per-LED data is not a configuration), changes only this zone.
local function write_zone(dev, z, mode, speed, bright, custom, r, g, b, double, c2)
	local base = buffer.create(CONFIG_LEN)
	buffer.copy(base, 0, snapshot, 0, CONFIG_LEN)
	if double and not direct_active then
		-- the vendor software sends the current state first, then the new one (spec 5).
		-- Use the snapshot, not a fresh read: the device lags right after a write, so a
		-- re-read returns stale data and would undo the previous zone's write (seen on 7D46).
		if not have_snapshot then
			local fresh = read_config(dev)
			if fresh ~= nil then
				base = fresh
			end
		end
		send_config(dev, base, false)
	end
	set_zone(base, z, mode, speed, bright, custom, r, g, b, c2)
	send_config(dev, base, false)
	buffer.copy(snapshot, 0, base, 0, CONFIG_LEN)
	have_snapshot = true
	direct_active = false
	z.last = { mode = mode, r = r, g = g, b = b }
end

------------------------------------------------------------------------------------------
-- Module
------------------------------------------------------------------------------------------

function M.probe(dev, _companions, settings)
	settings = settings or {}
	local cfg_board = BOARDS[dev.pid]
	if cfg_board == nil then
		return nil
	end

	local ok, cfg, n = pcall(read_config, dev)
	if not ok then
		return nil -- not the Mystic Light interface
	end
	if cfg == nil then
		zrgb.log(string.format(
			"unsupported Mystic Light feature report length %s (only the 185-byte variant is implemented)",
			tostring(n)
		))
		return nil
	end
	board = cfg_board
	buffer.copy(snapshot, 0, cfg, 0, CONFIG_LEN)
	have_snapshot = true
	direct_active = false
	save_on_shutdown = settings.save_on_shutdown == true

	local effects_decl = {}
	for _, e in ipairs(HW_EFFECTS) do
		local d = {
			id = e.id,
			name = e.name,
			colors = e.kind == "random" and 0 or (e.kind == "two" and 2 or 1),
			speed = true,
		}
		effects_decl[#effects_decl + 1] = d
	end

	zones = {}
	zone_order = {}
	local descr_zones = {}
	local settings_decl = {}

	-- JRGB headers own one slot each after the pipes in the per-LED layout (spec 6.2), when the
	-- board table gives them one.
	local jrgb_base = board.pipe1 + board.pipe2
	zones["jrgb1"] = { id = "jrgb1", off = Z_JRGB1, leds = 1,
		direct_base = board.jrgbs >= 1 and jrgb_base or nil, direct_count = 1 }
	zone_order[#zone_order + 1] = "jrgb1"
	descr_zones[#descr_zones + 1] = {
		id = "jrgb1",
		name = "JRGB1 (12V RGB)",
		leds = 1,
		kind = "single",
		realtime_whole = true,
		hardware_effects = effects_decl,
	}
	if board.jrgb2 then
		zones["jrgb2"] = { id = "jrgb2", off = Z_JRGB2, leds = 1,
			direct_base = board.jrgbs >= 2 and jrgb_base + 1 or nil, direct_count = 1 }
		zone_order[#zone_order + 1] = "jrgb2"
		descr_zones[#descr_zones + 1] = {
			id = "jrgb2",
			name = "JRGB2 (12V RGB)",
			leds = 1,
			kind = "single",
			realtime_whole = true,
			hardware_effects = effects_decl,
		}
	end

	-- Slot of each JRAINBOW header in the per-LED layout (spec 6.2).
	local layout_base = board.pipe1 + board.pipe2 + board.jrgbs
	for i = 1, 2 do
		local id = "jrainbow" .. i
		local key = id .. "_leds"
		settings_decl[#settings_decl + 1] = {
			key = key,
			name = "JRAINBOW" .. i .. " LED count",
			description = "Number of LEDs on JRAINBOW" .. i .. ". 1 = whole header as one colour (hardware modes only); 2.. enables per-LED streaming (max "
				.. MAX_RAINBOW_LEDS .. ").",
			type = "int",
			min = 1,
			max = MAX_RAINBOW_LEDS,
			default = 1,
		}
		local leds = settings[key]
		if type(leds) ~= "number" then
			leds = 1
		end
		leds = clamp(math.floor(leds), 1, MAX_RAINBOW_LEDS)
		zones[id] = {
			id = id,
			off = i == 1 and Z_JRAINBOW1 or Z_JRAINBOW2,
			leds = leds,
			direct_base = layout_base + (i - 1) * SYNC_RAINBOW_LEDS,
			direct_count = SYNC_RAINBOW_LEDS,
		}
		zone_order[#zone_order + 1] = id
		descr_zones[#descr_zones + 1] = {
			id = id,
			name = "JRAINBOW" .. i .. " (5V ARGB)",
			leds = leds,
			kind = leds == 1 and "single" or "linear",
			realtime_whole = leds == 1 or nil,
			hardware_effects = effects_decl,
		}
	end

	settings_decl[#settings_decl + 1] = {
		key = "save_on_shutdown",
		name = "Save to flash on exit",
		description = "Write the last hardware mode into the controller's flash when zerorgb closes, so it survives a power cycle. Off by default: normal operation never writes flash.",
		type = "bool",
		default = false,
	}

	zrgb.log(string.format("MS-%04X reports=%d zones=%d", dev.pid, CONFIG_LEN, #descr_zones))

	return {
		name = "MSI Mystic Light (" .. board.name .. ")",
		vendor = "MSI",
		device_type = "motherboard",
		max_fps = 20,
		zones = descr_zones,
		settings = settings_decl,
	}
end

function M.init(dev, _companions, _settings)
	local cfg = read_config(dev)
	if cfg ~= nil then
		buffer.copy(snapshot, 0, cfg, 0, CONFIG_LEN)
		have_snapshot = true
	end
end

function M.apply_mode(dev, zone_id, mode)
	local z = zones[zone_id]
	if z == nil then
		return false
	end
	local kind = mode.mode
	if kind == "off" or kind == "static" then
		local r, g, b = 0, 0, 0
		if kind == "static" then
			r, g, b = color_of(mode.color)
		end
		if direct_active and z.direct_base ~= nil then
			-- keep the per-LED stream alive: fill the zone inside the per-LED report
			fill_slots(z, r, g, b)
			send_direct(dev)
			-- remember it in the configuration restored when the per-LED mode ends
			set_zone(snapshot, z, MODE_STATIC, 0, 10, true, r, g, b)
			z.last = { mode = MODE_STATIC, r = r, g = g, b = b }
			return true
		end
		write_zone(dev, z, MODE_STATIC, 0, 10, true, r, g, b, true)
		return true
	elseif kind == "effect" then
		local e = HW_BY_ID[mode.effect]
		if e == nil then
			return false -- software effect: rendered through render()
		end
		local p = mode.params
		local custom = e.kind == "custom"
		-- Never write black: random-colour effects ignore the colour (custom flag off), but a
		-- black colour slot is the only difference left if the firmware does read it.
		local r, g, b = 255, 255, 255
		if e.kind ~= "random" and e.kind ~= "two" then
			local c = p and p.colors and p.colors[1]
			if c ~= nil then
				r, g, b = color_of(c)
				custom = true
			else -- no colour given: default to white (black would look like "off")
				r, g, b = 255, 255, 255
				custom = true
			end
		end
		local c2 = nil
		if e.kind == "two" then
			-- shifts between colour 1 and colour 2 (verified on MS-7D46 JRGB: both white
			-- = steady white, red + blue = red<->blue fade). Default red -> blue.
			local cs = p and p.colors
			r, g, b = 255, 0, 0
			c2 = { 0, 0, 255 }
			if cs and cs[1] then
				r, g, b = color_of(cs[1])
			end
			if cs and cs[2] then
				local r2, g2, b2 = color_of(cs[2])
				c2 = { r2, g2, b2 }
			end
		end
		write_zone(dev, z, e.mode, speed_level(p), brightness_level(p), custom, r, g, b, true, c2)
		return true
	end
	return false
end

function M.render(dev, frame)
	-- Enter the per-LED mode before any zone is handled, so whole-zone colours of headers with
	-- a slot in the layout go into the same report instead of leaving the mode every frame.
	local streamed = false
	for _, id in ipairs(zone_order) do
		local z = zones[id]
		if frame[id] ~= nil and z.direct_base ~= nil and z.leds > 1 then
			enter_direct(dev)
			break
		end
	end
	for _, id in ipairs(zone_order) do
		local colors = frame[id]
		local z = zones[id]
		if colors ~= nil then
			if direct_active and z.direct_base ~= nil and z.leds == 1 then
				fill_slots(z, buffer.readu8(colors, 0), buffer.readu8(colors, 1), buffer.readu8(colors, 2))
				streamed = true
			elseif z.direct_base == nil or z.leds == 1 then
				-- whole-zone colour through the configuration report (no flash write)
				local r = buffer.readu8(colors, 0)
				local g = buffer.readu8(colors, 1)
				local b = buffer.readu8(colors, 2)
				local l = z.last
				if direct_active or l == nil or l.mode ~= MODE_STATIC or l.r ~= r or l.g ~= g or l.b ~= b then
					write_zone(dev, z, MODE_STATIC, 0, 10, true, r, g, b, false)
				end
			else
				enter_direct(dev)
				buffer.copy(direct_buf, 5 + 3 * z.direct_base, colors, 0, 3 * z.leds)
				streamed = true
			end
		end
	end
	if streamed then
		send_direct(dev)
	end
end

-- A device left in the synchronised per-LED mode keeps showing the last frame: hand it back
-- to the last configuration. Flash is only written when the user opted in (spec 5).
function M.shutdown(dev)
	if not have_snapshot then
		return
	end
	if direct_active then
		local base = buffer.create(CONFIG_LEN)
		buffer.copy(base, 0, snapshot, 0, CONFIG_LEN)
		send_config(dev, base, false)
		direct_active = false
	end
	if save_on_shutdown then
		local base = buffer.create(CONFIG_LEN)
		buffer.copy(base, 0, snapshot, 0, CONFIG_LEN)
		send_config(dev, base, true)
	end
end

return M
