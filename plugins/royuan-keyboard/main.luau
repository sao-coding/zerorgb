-- Royuan (樂源) keyboards, VID 0x3151.
--
-- "legacy" profile (POJUN / Epomaker TH80 Pro class): hardware effects and one whole-keyboard
-- colour; every write may be stored in flash, so this profile never streams.
--
-- "per-key" profile (a model listed in layouts.luau, first one: PK02): additionally
--   * per-key static colours (host Direct mode) -> user picture 1 + mode 13. Assumed to write
--     flash: only on change, at least 2 s between pictures.
--   * realtime whole-keyboard colour (mode 21 + SET_DIRECT 0x0E stream), only when the setting
--     `realtime_direct` is on. Default off until `royuan-probe direct` proves it is RAM-only.
-- Software per-frame effects are never turned into pictures. See README.md and
-- docs/hardware/royuan-keyboard.md (what is verified and what is not).

local royuan = require("royuan")
local layouts = require("layouts")

local M = {}

local MIN_WRITE_INTERVAL_MS = 500
local MIN_PICTURE_INTERVAL_MS = 2000 -- picture to picture (flash)
local FRAME_GAP_MS = 50 -- between the 7 SET_USERPIC frames (vendor delay unknown)
local SETTLE_MS = 1000 -- after the last frame, before selecting mode 13 (vendor BIGCMDDELAY)
local REALTIME_FPS = 25

local EFFECTS = royuan.effects()
local EFFECTS_BY_ID = {}
for _, e in ipairs(EFFECTS) do
	EFFECTS_BY_ID[e.id] = e
end

local random_colors = false
local realtime = false
local realtime_default = false -- the model's default (layout.realtime)
local restore = nil -- LEDPARAM to put back when realtime colour ends (raw fields), see enter_realtime
local layout = nil -- chosen layout table, nil = legacy single-LED behaviour
local rep_led = 1 -- LED whose colour stands for the whole keyboard in realtime mode (the most central key)
local leds = nil -- layout LEDs that have a key (host LED i = leds[i])
local algo = royuan.CHECKSUM_PROFILES.legacy

local pending = nil -- latest requested hardware state, not yet written
local last_sent = nil -- last SET_LEDPARAM state we wrote (nil after a picture / screen select)
local last_write_at = nil -- zrgb.clock() of the last SET_LEDPARAM
local device_mode = "hw" -- hw | pic | screen: what the keyboard currently shows
local apply_called = false -- apply_mode ran since the last flush (otherwise the host set Direct)
local sw_mode = nil -- nil | "direct" | "realtime" | "refused" (how render frames are used)
local last_pic = nil
local last_pic_at = nil
local pending_pic = nil
local warned = false

local function warn_once(msg)
	if not warned then
		warned = true
		zrgb.log("royuan-keyboard: " .. msg)
	end
end

function M.probe(dev, companions, settings)
	random_colors = settings ~= nil and settings.random_colors == true
	-- Setting "model" (generic | a layout name). "layout" is the deprecated name of the same setting.
	local choice = settings ~= nil and (settings.model or (settings.layout ~= "none" and settings.layout)) or nil
	choice = choice or "generic"
	layout = nil
	if choice ~= "generic" then
		layout = royuan.layout_by_name(layouts, choice)
		if layout == nil then
			zrgb.log("royuan-keyboard: unknown model " .. tostring(choice) .. ", using the generic profile")
		end
	end
	leds = nil
	realtime_default = layout ~= nil and layout.realtime == true
	if settings ~= nil and type(settings.realtime_direct) == "boolean" then
		realtime = layout ~= nil and settings.realtime_direct
	else
		realtime = realtime_default
	end
	if layout ~= nil then
		leds = royuan.layout_leds(layout)
		algo = layout.checksum or royuan.CHECKSUM_PROFILES.legacy
		rep_led = royuan.central_led(leds)
	else
		algo = royuan.CHECKSUM_PROFILES.legacy
	end

	local hw = {}
	for _, e in ipairs(EFFECTS) do
		hw[#hw + 1] = { id = e.id, name = e.id:sub(4), colors = e.spec.colors, speed = e.spec.speed ~= nil }
	end
	local zone
	if leds ~= nil then
		-- LED i of the zone is leds[i]; led_info gives the UI its key name and rectangle.
		local info = {}
		for i, l in ipairs(leds) do
			info[i] = { name = l.key, x = l.x, y = l.y, w = l.w, h = l.h }
		end
		zone = {
			id = "keyboard", name = "Keyboard", leds = #leds, kind = "linear", hardware_effects = hw,
			realtime_whole = realtime, led_info = info,
		}
	else
		zone = { id = "keyboard", name = "Keyboard", leds = 1, kind = "single", hardware_effects = hw }
	end
	local layout_options = { { value = "generic", name = "Generic (built-in effects only)" } }
	for _, l in ipairs(layouts) do
		layout_options[#layout_options + 1] = { value = l.name, name = l.display_name }
	end
	return {
		name = layout ~= nil and layout.display_name or "Royuan Keyboard",
		vendor = "Royuan",
		device_type = "keyboard",
		max_fps = (layout ~= nil and realtime) and REALTIME_FPS or 1,
		zones = { zone },
		settings = {
			{
				key = "random_colors", name = "Random colours", type = "bool", default = false,
				description = "Let the keyboard pick random/rainbow colours in effects that support it (ignores the chosen colour).",
			},
			{
				key = "model", name = "Model", type = "choice", default = "generic", options = layout_options,
				description = "Keyboard model. Pick one for per-key lighting; Generic only has the built-in effects and one colour. The model cannot be detected, so it is chosen by hand.",
			},
			{
				key = "realtime_direct", name = "Realtime colour", type = "bool", default = realtime_default,
				description = "Software effects drive the whole keyboard with the colour of its central key through mode 21 + 0x0E (models with a verified 0x0E only; on by default there). Without it software effects are refused.",
			},
		},
	}
end

function M.init(dev, companions, settings)
	pending = nil
	last_sent = nil
	last_write_at = nil
	device_mode = "hw"
	apply_called = false
	sw_mode = nil
	restore = nil
	last_pic = nil
	last_pic_at = nil
	pending_pic = nil
	warned = false
end

-- Writes one SET_LEDPARAM packet, at least MIN_WRITE_INTERVAL_MS after the previous one.
local function send_ledparam(dev, packet)
	if last_write_at ~= nil then
		local wait = MIN_WRITE_INTERVAL_MS - (zrgb.clock() - last_write_at)
		if wait > 0 then
			zrgb.sleep(math.ceil(wait))
		end
	end
	dev:send_feature(packet)
	last_write_at = zrgb.clock()
end

-- Records the requested state only. The write happens in flush(), once per host pass, and only if
-- the state differs from what was last sent.
function M.apply_mode(dev, zone_id, mode)
	apply_called = true
	local state = royuan.state_for(mode, EFFECTS_BY_ID, random_colors)
	if state ~= nil then
		pending = state
		sw_mode = nil
		return true
	end
	-- Software effect: needs one frame at a time. Per-key pictures are never written for it.
	if layout ~= nil and realtime then
		sw_mode = "realtime"
	else
		sw_mode = "refused"
		zrgb.log("royuan-keyboard: software effects are not supported (flash safety); use a hw: effect, static or per-key colours")
	end
	return false
end

-- Read GET_LEDPARAM (BIT7, verified on a PK02). Returns raw fields or nil.
local function read_ledparam(dev)
	local ok, state = pcall(function()
		dev:send_feature(royuan.get_ledparam_packet(algo))
		for _ = 1, 5 do
			zrgb.sleep(80)
			local st = royuan.parse_ledparam(dev:get_feature(0, 65))
			if st ~= nil then
				return st
			end
		end
		return nil
	end)
	return ok and state or nil
end

-- Remember what to put back when realtime colour ends, then select mode 21 once.
local function enter_realtime(dev)
	if device_mode == "hw" and last_sent ~= nil then
		restore = royuan.build_packet(last_sent, algo)
	elseif device_mode == "pic" then
		restore = royuan.userpic_select_packet(algo)
	else
		local st = read_ledparam(dev)
		restore = st ~= nil and royuan.ledparam_packet(st, algo) or nil
	end
	send_ledparam(dev, royuan.screen_select_packet(algo))
	device_mode = "screen"
	last_sent = nil
end

local function write_picture(dev, pic)
	if royuan.same_picture(pic, last_pic) then
		pending_pic = nil
		if device_mode ~= "pic" then
			send_ledparam(dev, royuan.userpic_select_packet(algo))
			device_mode = "pic"
			last_sent = nil
		end
		return
	end
	if last_pic_at ~= nil and zrgb.clock() - last_pic_at < MIN_PICTURE_INTERVAL_MS then
		pending_pic = pic -- written by the next render / flush that is allowed to
		return
	end
	pending_pic = nil
	last_pic_at = zrgb.clock()
	for _, f in ipairs(royuan.userpic_frames(pic, algo)) do
		dev:send_feature(f)
		zrgb.sleep(FRAME_GAP_MS)
	end
	last_pic = pic
	zrgb.sleep(SETTLE_MS)
	send_ledparam(dev, royuan.userpic_select_packet(algo))
	device_mode = "pic"
	last_sent = nil
end

function M.flush(dev)
	-- A pass that changed the zone's mode without calling apply_mode is a Direct (per-key) mode.
	if not apply_called and layout ~= nil then
		sw_mode = "direct"
	end
	apply_called = false

	local state = pending
	pending = nil
	if state ~= nil and not royuan.same_state(state, last_sent) then
		send_ledparam(dev, royuan.build_packet(state, algo))
		last_sent = state
		device_mode = "hw"
	end
	if pending_pic ~= nil and sw_mode == "direct" then
		write_picture(dev, pending_pic)
	end
end

function M.render(dev, frame)
	local buf = frame.keyboard
	if buf == nil or layout == nil or leds == nil then
		return -- legacy profile: software frames are never translated into writes
	end
	if sw_mode == "direct" then
		write_picture(dev, royuan.picture_from_frame(leds, buf))
	elseif sw_mode == "realtime" then
		if device_mode ~= "screen" then
			enter_realtime(dev)
		end
		-- One colour for the whole keyboard (mode 21 + 0x0E): the central key's colour, so a wave
		-- cycles through its colours instead of averaging to grey.
		local o = (rep_led - 1) * 3
		local r, g, b = buffer.readu8(buf, o), buffer.readu8(buf, o + 1), buffer.readu8(buf, o + 2)
		dev:send_feature(royuan.direct_packet(r, g, b, algo))
	end
end

-- Leaving realtime colour: put back the LEDPARAM that was active before mode 21 (the selected
-- hardware effect, the picture mode, or the state read from the keyboard). Otherwise nothing is
-- written on shutdown.
function M.shutdown(dev)
	if device_mode == "screen" and restore ~= nil then
		send_ledparam(dev, restore)
		device_mode = "hw"
	end
end

return M
