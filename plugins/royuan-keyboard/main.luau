-- Royuan (樂源) keyboards, "legacy" profile: POJUN / Epomaker TH80 Pro class, VID 0x3151.
-- Hardware effects and one whole-keyboard colour only. See README.md for the safety rules:
-- the keyboard may store every SET_LED_PARAMS (flash), so this plugin never streams.

local royuan = require("royuan")

local M = {}

local MIN_WRITE_INTERVAL_MS = 500

local EFFECTS = royuan.effects()
local EFFECTS_BY_ID = {}
for _, e in ipairs(EFFECTS) do
	EFFECTS_BY_ID[e.id] = e
end

local random_colors = false
local pending = nil -- latest requested state, not yet written
local last_sent = nil -- state of the last write (the keyboard has no readback)
local last_write_at = nil -- zrgb.clock() of the last write

function M.probe(dev, companions, settings)
	-- No device traffic here: the legacy profile has no readback and every write may be stored.
	random_colors = settings ~= nil and settings.random_colors == true
	local hw = {}
	for _, e in ipairs(EFFECTS) do
		hw[#hw + 1] = { id = e.id, name = e.id:sub(4), colors = e.spec.colors, speed = e.spec.speed ~= nil }
	end
	return {
		name = "Royuan Keyboard",
		vendor = "Royuan",
		max_fps = 1,
		zones = {
			{ id = "keyboard", name = "Keyboard", leds = 1, kind = "single", hardware_effects = hw },
		},
		settings = {
			{
				key = "random_colors", name = "Random colours", type = "bool", default = false,
				description = "Let the keyboard pick random/rainbow colours in effects that support it (ignores the chosen colour).",
			},
		},
	}
end

function M.init(dev, companions, settings)
	pending = nil
	last_sent = nil
	last_write_at = nil
end

-- Records the requested state only. The write happens in flush(), once per host pass, and only if
-- the state differs from what was last sent.
function M.apply_mode(dev, zone_id, mode)
	local state = royuan.state_for(mode, EFFECTS_BY_ID, random_colors)
	if state == nil then
		-- Software effects / direct would need one write per frame: refused on purpose.
		zrgb.log("royuan-keyboard: software effects are not supported (flash safety); use a hw: effect or static")
		return false
	end
	pending = state
	return true
end

function M.flush(dev)
	local state = pending
	pending = nil
	if state == nil or royuan.same_state(state, last_sent) then
		return
	end
	if last_write_at ~= nil then
		local wait = MIN_WRITE_INTERVAL_MS - (zrgb.clock() - last_write_at)
		if wait > 0 then
			zrgb.sleep(math.ceil(wait))
		end
	end
	dev:send_feature(royuan.build_packet(state))
	last_sent = state
	last_write_at = zrgb.clock()
end

-- Software frames are never translated into writes.
function M.render(dev, frame) end

-- Nothing is written on shutdown: the keyboard keeps its last stored state.
function M.shutdown(dev) end

return M
