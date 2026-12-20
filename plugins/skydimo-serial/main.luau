-- zerorgb plugin for Skydimo USB-serial monitor backlight strips (CH340, 115200 baud).
-- Protocol and model table ported from the MIT-licensed Skydimo controller (see NOTICE).

local protocol = require("protocol")

local M = {}

local BAUD = 115200
local ZONE_ID = "leds"

-- Set in probe.
local led_count = 0
local frame = nil
-- zrgb.clock() of the last frame written; nil until the first render.
local last_write = nil

-- Sends the identify command and returns `model, serial`, or nil when the port is not a
-- Skydimo controller (another gadget behind the same CH340, or silence).
local function identify(dev)
	dev:clear_input()
	dev:write(protocol.IDENTIFY_COMMAND)
	local reply = ""
	for _ = 1, protocol.IDENTIFY_READS do
		local chunk = dev:read(protocol.IDENTIFY_MAX_BYTES - #reply, protocol.IDENTIFY_READ_MS)
		if buffer.len(chunk) > 0 then
			reply = reply .. buffer.tostring(chunk)
			if string.find(reply, "[\r\n]") or #reply >= protocol.IDENTIFY_MAX_BYTES then
				break
			end
		end
	end
	return protocol.parse_identity(reply)
end

function M.probe(dev, companions, settings)
	local model, serial = identify(dev)
	if model == nil then
		return nil -- not a Skydimo: the host releases the port
	end
	local layout = protocol.layout(model)
	led_count = layout.total
	frame = buffer.create(protocol.HEADER_LEN + led_count * 3)
	if layout.known then
		zrgb.log(string.format("%s: %d LEDs (%s)%s", model, led_count, layout.layout,
			serial and (", id " .. serial) or ""))
	else
		zrgb.log(string.format("%s: unknown model, driving %d LEDs as one strip", model, led_count))
	end
	local zone = { id = ZONE_ID, name = "LEDs", leds = led_count, kind = "linear" }
	local positions = protocol.positions(layout)
	if positions ~= nil then
		zone.positions = positions
	end
	return {
		name = "Skydimo " .. model,
		vendor = "Skydimo",
		device_type = "led_strip",
		max_fps = protocol.max_fps(led_count, BAUD),
		zones = { zone },
	}
end

function M.render(dev, frames)
	local leds = frames[ZONE_ID]
	if leds == nil then
		return
	end
	protocol.fill_frame(frame, led_count, leds)
	dev:write(frame)
	last_write = zrgb.clock()
end

-- The strip goes dark when it hears nothing for a moment, and the host sends a static colour
-- only once. So the last frame is written again when no render did for a while.
function M.tick(dev)
	if protocol.keepalive_due(zrgb.clock(), last_write) then
		dev:write(frame)
		last_write = zrgb.clock()
	end
end

function M.shutdown(dev)
	-- Leave the strip dark.
	dev:write(protocol.encode_frame(led_count, nil))
	last_write = nil
end

return M
