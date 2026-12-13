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
local RF_OFFLINE_RETRY_MS = 2000 -- after the receiver reported the keyboard unreachable, try again this late
-- Over 2.4 GHz the vendor app waits longer (vendor app facts): +800 ms after a mode change, 400 ms
-- after switching to realtime colour, 5 ms between picture frames.
local RF_MODE_EXTRA_MS = 800
local RF_REALTIME_SETTLE_MS = 400
local RF_FRAME_GAP_MS = 5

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
-- 2.4 GHz receiver (pid 0x4011): every packet goes through the relay exchange (royuan.relay_*).
local relay = false
local rf_offline = false -- the last exchange found the keyboard unreachable (off / asleep)
local rf_retry_at = 0 -- zrgb.clock() before which no new attempt is made while offline
local last_direct = nil -- last 0x0E colour sent over the receiver (sent only on change there)

local function warn_once(msg)
	if not warned then
		warned = true
		zrgb.log("royuan-keyboard: " .. msg)
	end
end

function M.probe(dev, companions, settings)
	relay = royuan.DONGLE_PIDS[dev.pid] == true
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
		max_fps = (layout ~= nil and realtime) and (relay and royuan.RF_REALTIME_FPS or REALTIME_FPS) or 1,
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
	relay = royuan.DONGLE_PIDS[dev.pid] == true
	rf_offline = false
	rf_retry_at = 0
	last_direct = nil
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

-- zrgb.sleep takes at most 1000 ms per call.
local function sleep_ms(ms)
	while ms > 0 do
		local step = math.min(ms, 1000)
		zrgb.sleep(math.ceil(step))
		ms = ms - step
	end
end

-- Receiver bookkeeping: log once when the keyboard becomes unreachable and once when it is back.
local function rf_mark(ok)
	if ok then
		if rf_offline then
			rf_offline = false
			zrgb.log("royuan-keyboard: keyboard reachable again through the receiver")
		end
	else
		rf_retry_at = zrgb.clock() + RF_OFFLINE_RETRY_MS
		if not rf_offline then
			rf_offline = true
			zrgb.log("royuan-keyboard: keyboard unreachable through the receiver (off or asleep); writes are skipped and retried")
		end
	end
end

local function rf_blocked()
	return relay and rf_offline and zrgb.clock() < rf_retry_at
end

-- Sends one packet (through the relay exchange on the receiver). false = the keyboard cannot be
-- reached, nothing was sent; the caller keeps its request and retries later.
local function tx(dev, packet)
	if not relay then
		dev:send_feature(packet)
		return true
	end
	if rf_blocked() then
		return false
	end
	local ok = royuan.relay_set(dev, zrgb.sleep, packet)
	rf_mark(ok)
	return ok
end

-- GET exchange on the receiver: the keyboard's reply buffer or nil.
local function rx(dev, packet)
	if rf_blocked() then
		return nil
	end
	local reply, why = royuan.relay_get(dev, zrgb.sleep, packet)
	if reply ~= nil then
		rf_mark(true)
	elseif why == "offline" then
		rf_mark(false)
	end
	return reply
end

-- Writes one SET_LEDPARAM packet, at least MIN_WRITE_INTERVAL_MS after the previous one. false =
-- keyboard unreachable (receiver only), nothing written.
local function send_ledparam(dev, packet)
	if rf_blocked() then
		return false
	end
	if last_write_at ~= nil then
		local wait = MIN_WRITE_INTERVAL_MS + (relay and RF_MODE_EXTRA_MS or 0) - (zrgb.clock() - last_write_at)
		if wait > 0 then
			sleep_ms(wait)
		end
	end
	if not tx(dev, packet) then
		return false
	end
	last_write_at = zrgb.clock()
	return true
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
		if relay then
			local reply = rx(dev, royuan.get_ledparam_packet(algo))
			return reply ~= nil and royuan.parse_ledparam(reply) or nil
		end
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

-- Remember what to put back when realtime colour ends, then select mode 21 once. false =
-- keyboard unreachable (still in the previous mode).
local function enter_realtime(dev)
	if rf_blocked() then
		return false
	end
	if device_mode == "hw" and last_sent ~= nil then
		restore = royuan.build_packet(last_sent, algo)
	elseif device_mode == "pic" then
		restore = royuan.userpic_select_packet(algo)
	else
		local st = read_ledparam(dev)
		restore = st ~= nil and royuan.ledparam_packet(st, algo) or nil
	end
	if not send_ledparam(dev, royuan.screen_select_packet(algo)) then
		return false
	end
	device_mode = "screen"
	last_sent = nil
	last_direct = nil
	if relay then
		zrgb.sleep(RF_REALTIME_SETTLE_MS)
	end
	return true
end

local function write_picture(dev, pic)
	if royuan.same_picture(pic, last_pic) then
		pending_pic = nil
		if device_mode ~= "pic" and send_ledparam(dev, royuan.userpic_select_packet(algo)) then
			device_mode = "pic"
			last_sent = nil
		end
		return
	end
	if last_pic_at ~= nil and zrgb.clock() - last_pic_at < MIN_PICTURE_INTERVAL_MS then
		pending_pic = pic -- written by the next render / flush that is allowed to
		return
	end
	if rf_blocked() then
		pending_pic = pic
		return
	end
	pending_pic = nil
	last_pic_at = zrgb.clock()
	for _, f in ipairs(royuan.userpic_frames(pic, algo)) do
		if not tx(dev, f) then
			pending_pic = pic -- keyboard unreachable: retried by the next flush / render
			return
		end
		zrgb.sleep(relay and RF_FRAME_GAP_MS or FRAME_GAP_MS)
	end
	last_pic = pic
	sleep_ms(SETTLE_MS + (relay and RF_MODE_EXTRA_MS or 0))
	if send_ledparam(dev, royuan.userpic_select_packet(algo)) then
		device_mode = "pic"
		last_sent = nil
	end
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
		if send_ledparam(dev, royuan.build_packet(state, algo)) then
			last_sent = state
			device_mode = "hw"
		elseif pending == nil then
			pending = state -- keyboard unreachable: retried by the next flush
		end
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
		if device_mode ~= "screen" and not enter_realtime(dev) then
			return
		end
		-- One colour for the whole keyboard (mode 21 + 0x0E): the central key's colour, so a wave
		-- cycles through its colours instead of averaging to grey.
		local o = (rep_led - 1) * 3
		local r, g, b = buffer.readu8(buf, o), buffer.readu8(buf, o + 1), buffer.readu8(buf, o + 2)
		if relay then
			-- A relayed SET is slow: only send when the colour changed.
			local c = r * 65536 + g * 256 + b
			if c ~= last_direct and tx(dev, royuan.direct_packet(r, g, b, algo)) then
				last_direct = c
			end
		else
			dev:send_feature(royuan.direct_packet(r, g, b, algo))
		end
	end
end

-- Leaving realtime colour: put back the LEDPARAM that was active before mode 21 (the selected
-- hardware effect, the picture mode, or the state read from the keyboard). Otherwise nothing is
-- written on shutdown.
function M.shutdown(dev)
	if device_mode == "screen" and restore ~= nil then
		if send_ledparam(dev, restore) then
			device_mode = "hw"
		end
	end
end

return M
