-- zerorgb plugin for the wired Lian Li UNI HUB of the UNI FAN SL (SL120 / SL140) and SL V2.
-- Protocol notes: docs/protocol.md. Sources: see NOTICE.

local M = {}

local REPORT_ID = 0xE0
local PORTS = 4
local LEDS_PER_FAN = 16
local PALETTE = 4 -- colour slots per fan for every effect except static and breathing

local CMD_DELAY = 20 -- ms after each command, as the vendor software does
local FRAME_DELAY = 5 -- ms after each report while streaming

local MODE_STATIC = 0x01
local MODE_BREATHING = 0x02

local SL = {
	name = "UNI HUB SL",
	max_fans = 4,
	reg_quantity = 0x32,
	reg_argb_sync = 0x30,
	frame = 1,
	v2 = false,
}
local SL_V2 = {
	name = "UNI HUB SL V2",
	max_fans = 6,
	reg_quantity = 0x60,
	reg_argb_sync = 0x61,
	frame = 4,
	v2 = true,
}
local MODELS = { [0xA100] = SL, [0xA103] = SL_V2, [0xA105] = SL_V2 }

local EFFECTS = {
	{ id = "hw:rainbow", name = "Rainbow", mode = 0x05, colors = 0 },
	{ id = "hw:rainbow_morph", name = "Rainbow Morph", mode = 0x04, colors = 0 },
	{ id = "hw:breathing", name = "Breathing", mode = MODE_BREATHING, colors = 1 },
	{ id = "hw:color_cycle", name = "Color Cycle", mode = 0x23, colors = 3 },
	{ id = "hw:runway", name = "Runway", mode = 0x1C, colors = 2 },
	{ id = "hw:meteor", name = "Meteor", mode = 0x24, colors = 2 },
	{ id = "hw:staggered", name = "Staggered", mode = 0x18, colors = 2 },
	{ id = "hw:tide", name = "Tide", mode = 0x1A, colors = 2 },
	{ id = "hw:mixing", name = "Mixing", mode = 0x1E, colors = 2 },
	{ id = "hw:stack", name = "Stack", mode = 0x20, colors = 1 },
	{ id = "hw:stack_multi", name = "Stack Multi Color", mode = 0x21, colors = 0 },
	{ id = "hw:neon", name = "Neon", mode = 0x22, colors = 0 },
	{ id = "hw:groove", name = "Groove", mode = 0x27, colors = 1, v2 = true },
	{ id = "hw:render", name = "Render", mode = 0x28, colors = 4, v2 = true },
	{ id = "hw:tunnel", name = "Tunnel", mode = 0x29, colors = 4, v2 = true },
}
local EFFECT_BY_ID = {}
for _, e in EFFECTS do
	EFFECT_BY_ID[e.id] = e
end

-- Used when the user gave fewer colours than the effect takes; black slots would look like "off".
local DEFAULT_COLORS = {
	{ r = 255, g = 0, b = 0 },
	{ r = 0, g = 0, b = 255 },
	{ r = 0, g = 255, b = 0 },
	{ r = 255, g = 255, b = 255 },
}

-- State (one VM per hub)
local model = SL
local ports = {} -- "port1".. -> { index, fans, streamed }; only ports with fans
local lighting_taken = false

local function command(dev, ...)
	dev:send_feature({ REPORT_ID, ... })
	zrgb.sleep(CMD_DELAY)
end

-- The hub shows the motherboard's ARGB signal while passthrough is on, whatever it is sent.
local function take_lighting(dev)
	if not lighting_taken then
		command(dev, 0x10, model.reg_argb_sync, 0, 0, 0)
		lighting_taken = true
	end
end

-- Wire order is R, B, G.
local function write_led(report, i, r, g, b)
	local o = 2 + 3 * i
	buffer.writeu8(report, o, r)
	buffer.writeu8(report, o + 1, b)
	buffer.writeu8(report, o + 2, g)
end

local function color_report(port, entries_per_fan)
	local report = buffer.create(2 + 3 * entries_per_fan * model.max_fans)
	buffer.writeu8(report, 0, REPORT_ID)
	buffer.writeu8(report, 1, 0x30 + port.index)
	return report
end

local function solid_report(port, c)
	local report = color_report(port, LEDS_PER_FAN)
	for i = 0, port.fans * LEDS_PER_FAN - 1 do
		write_led(report, i, c.r, c.g, c.b)
	end
	return report
end

local function apply(dev, port, report, mode, speed, direction, brightness)
	take_lighting(dev)
	port.streamed = nil
	dev:write(report)
	zrgb.sleep(CMD_DELAY)
	command(dev, 0x10 + port.index, mode, speed, direction, brightness)
	command(dev, 0x60, 0, model.frame)
end

-- 0..100 -> the hub's five steps: +2 (slowest) .. -2 (fastest) as a signed byte.
local function speed_byte(percent)
	local step = math.clamp(math.floor(percent / 25 + 0.5), 0, 4)
	return bit32.band(2 - step, 0xFF)
end

-- 0..100 -> 0 (full) .. 3 (dim), 8 = off.
local function brightness_byte(percent)
	if percent <= 0 then
		return 8
	end
	return math.clamp(4 - math.floor(percent / 25 + 0.5), 0, 3)
end

function M.probe(dev, _companions, settings)
	settings = settings or {}
	local m = MODELS[dev.pid]
	if m == nil then
		return nil
	end
	model = m
	ports = {}

	local effects = {}
	for _, e in EFFECTS do
		if model.v2 or not e.v2 then
			table.insert(effects, { id = e.id, name = e.name, colors = e.colors, speed = true })
		end
	end

	local zones, declared = {}, {}
	for i = 1, PORTS do
		local id = "port" .. i
		local key = id .. "_fans"
		table.insert(declared, {
			key = key,
			name = "Port " .. i .. " fan count",
			description = "Number of fans on port " .. i .. ". The hub cannot detect it. 0 = port not used.",
			type = "int",
			min = 0,
			max = model.max_fans,
			default = 3,
		})
		local count = settings[key]
		if type(count) ~= "number" then
			count = 3
		end
		count = math.clamp(math.floor(count), 0, model.max_fans)
		if count > 0 then
			ports[id] = { index = i - 1, fans = count }
			table.insert(zones, {
				id = id,
				name = "Port " .. i,
				leds = count * LEDS_PER_FAN,
				kind = "linear",
				hardware_effects = effects,
			})
		end
	end

	return {
		name = "Lian Li " .. model.name,
		vendor = "Lian Li",
		device_type = "fan",
		max_fps = 15, -- four ports take 40 ms of pauses per frame
		zones = zones,
		settings = declared,
	}
end

function M.init(dev)
	lighting_taken = false
	for i = 1, PORTS do
		local port = ports["port" .. i]
		if port ~= nil then
			command(dev, 0x10, model.reg_quantity, port.index * 16 + port.fans, 0, 0)
		end
	end
end

function M.apply_mode(dev, zone_id, mode)
	local port = ports[zone_id]
	if port == nil then
		return false
	end
	if mode.mode == "off" or mode.mode == "static" then
		local c = mode.mode == "static" and mode.color or { r = 0, g = 0, b = 0 }
		apply(dev, port, solid_report(port, c), MODE_STATIC, 0, 0, 0)
		return true
	end
	local e = mode.mode == "effect" and EFFECT_BY_ID[mode.effect]
	if not e or (e.v2 and not model.v2) then
		return false -- software effect: streamed through render()
	end

	local params = mode.params or {}
	local colors = params.colors or {}
	local report
	if e.mode == MODE_BREATHING then
		report = solid_report(port, colors[1] or DEFAULT_COLORS[1])
	else
		report = color_report(port, PALETTE)
		for fan = 0, model.max_fans - 1 do
			for slot = 1, e.colors do
				local c = colors[slot] or DEFAULT_COLORS[slot]
				write_led(report, fan * PALETTE + slot - 1, c.r, c.g, c.b)
			end
		end
	end
	apply(
		dev,
		port,
		report,
		e.mode,
		speed_byte(params.speed or 50),
		params.reverse and 1 or 0,
		brightness_byte(params.brightness or 100)
	)
	return true
end

function M.render(dev, frame)
	for i = 1, PORTS do
		local id = "port" .. i
		local port, colors = ports[id], frame[id]
		if port ~= nil and colors ~= nil then
			local report = color_report(port, LEDS_PER_FAN)
			for led = 0, port.fans * LEDS_PER_FAN - 1 do
				local o = 3 * led
				write_led(
					report,
					led,
					buffer.readu8(colors, o),
					buffer.readu8(colors, o + 1),
					buffer.readu8(colors, o + 2)
				)
			end
			local content = buffer.tostring(report)
			if port.streamed ~= content then
				take_lighting(dev)
				dev:write(report)
				zrgb.sleep(FRAME_DELAY)
				dev:send_feature({ REPORT_ID, 0x10 + port.index, MODE_STATIC, 0, 0, 0 })
				zrgb.sleep(FRAME_DELAY)
				port.streamed = content
			end
		end
	end
end

return M
