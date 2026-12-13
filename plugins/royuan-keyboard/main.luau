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
-- What the user asked for last, so it can be written again when the keyboard wakes up and put
-- back when realtime colour (RAM only) ends. A picture lives in keyboard flash and stays on exit.
local want_kind = nil -- "hw" | "pic" | "realtime" | nil (nothing requested yet)
local base_kind = nil -- last request that is not realtime: "hw" | "pic" | nil
local want_state = nil -- the hw state of the last "hw" request
local want_pic = nil -- the picture of the last "pic" request
local kbd_checked = false -- the keyboard's picture was compared with ours (or written) since the last unknown state
local wake_pending = false -- the receiver found the keyboard reachable again: re-apply once
local tick_misses = 0 -- consecutive status polls that said "keyboard not reachable"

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
	want_kind, base_kind, want_state, want_pic = nil, nil, nil, nil
	kbd_checked = false
	wake_pending = false
	tick_misses = 0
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
			wake_pending = true
			zrgb.log("royuan-keyboard: keyboard reachable again through the receiver; the current state is applied again")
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
		want_kind, base_kind, want_state = "hw", "hw", state
		return true
	end
	-- Software effect: needs one frame at a time. Per-key pictures are never written for it.
	if layout ~= nil and realtime then
		sw_mode = "realtime"
		want_kind = "realtime"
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
	-- What to put back: the last state the user applied through the app (not the state the
	-- keyboard had before the app started); only when there is none, what the keyboard reports.
	if base_kind == "hw" and want_state ~= nil then
		restore = royuan.build_packet(want_state, algo)
	elseif base_kind == "pic" then
		restore = royuan.userpic_select_packet(algo)
	elseif device_mode == "hw" and last_sent ~= nil then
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

-- The keyboard's stored picture (picture layer 0) as a 1-based array like royuan.picture_from_frame
-- builds, or nil when it cannot be read. Raw 64 byte pages; 6 pages x 6 GETs are ~2 s over the receiver.
local function read_picture(dev)
	local pic = table.create(royuan.PIC_BYTES, 0)
	for page = 0, royuan.PIC_PAGES - 1 do
		local req = royuan.get_userpic_packet(page, algo)
		local reply
		if relay then
			reply = rx(dev, req)
		else
			dev:send_feature(req)
			zrgb.sleep(80)
			reply = dev:get_feature(0, 65)
		end
		if reply == nil or buffer.len(reply) < 65 then
			return nil
		end
		for i = 0, 63 do
			pic[page * 64 + i + 1] = buffer.readu8(reply, i + 1)
		end
	end
	return pic
end

-- Select the picture mode, but only when the keyboard is not in it already (a LEDPARAM write may
-- be stored in flash). false = not done (keyboard unreachable): the caller keeps the request.
local function ensure_picture_mode(dev)
	local st = read_ledparam(dev)
	if st ~= nil and st.mode == royuan.MODE_USERPIC and st.option == 0 then
		device_mode = "pic"
		last_sent = nil
		return true
	end
	if send_ledparam(dev, royuan.userpic_select_packet(algo)) then
		device_mode = "pic"
		last_sent = nil
		return true
	end
	return false
end

local function write_picture(dev, pic)
	want_kind, base_kind, want_pic = "pic", "pic", pic
	if royuan.same_picture(pic, last_pic) then
		pending_pic = nil
		if device_mode ~= "pic" and not ensure_picture_mode(dev) then
			pending_pic = pic -- retried by the next pass
		end
		return
	end
	if not kbd_checked then
		-- Unknown keyboard content (app start, after a wake): compare before writing flash.
		if rf_blocked() then
			pending_pic = pic
			return
		end
		local ok, kp = pcall(read_picture, dev)
		if ok and kp ~= nil then
			kbd_checked = true
			if royuan.same_picture(pic, kp) then
				zrgb.log("royuan-keyboard: the keyboard already holds this picture, flash not written")
				last_pic = pic
				pending_pic = nil
				if device_mode ~= "pic" and not ensure_picture_mode(dev) then
					pending_pic = pic
				else
					wake_pending = false
				end
				return
			end
			if relay then
				pending_pic = pic -- the write is its own pass (call budget)
				return
			end
		elseif relay and rf_offline then
			pending_pic = pic
			return
		else
			kbd_checked = true -- unreadable: write it
		end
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
			-- keyboard unreachable, possibly half written: nothing is known about its picture now
			pending_pic = pic
			last_pic = nil
			kbd_checked = false
			return
		end
		zrgb.sleep(relay and RF_FRAME_GAP_MS or FRAME_GAP_MS)
	end
	last_pic = pic
	kbd_checked = true
	sleep_ms(SETTLE_MS + (relay and RF_MODE_EXTRA_MS or 0))
	if send_ledparam(dev, royuan.userpic_select_packet(algo)) then
		device_mode = "pic"
		last_sent = nil
		wake_pending = false
	else
		pending_pic = pic -- the picture is written, the mode select is retried
	end
end

-- The keyboard became reachable again: nothing is known about what it shows, so the current
-- request is written again once (hardware state) or compared / written again (picture).
local function apply_wake()
	if not wake_pending then
		return
	end
	wake_pending = false
	last_sent = nil
	last_direct = nil
	last_pic = nil
	kbd_checked = false
	device_mode = "unknown"
	if want_kind == "hw" and want_state ~= nil then
		pending = want_state
	elseif want_kind == "pic" and want_pic ~= nil then
		pending_pic = want_pic
	end
end

local function flush_pending(dev)
	local state = pending
	pending = nil
	if state ~= nil and not royuan.same_state(state, last_sent) then
		if send_ledparam(dev, royuan.build_packet(state, algo)) then
			last_sent = state
			device_mode = "hw"
			wake_pending = false -- just written: nothing more to re-apply after a wake
		elseif pending == nil then
			pending = state -- keyboard unreachable: retried by the next flush / tick
		end
	end
	if pending_pic ~= nil and sw_mode == "direct" then
		write_picture(dev, pending_pic)
	end
end

function M.flush(dev)
	apply_wake()
	-- A pass that changed the zone's mode without calling apply_mode is a Direct (per-key) mode.
	if not apply_called and layout ~= nil then
		sw_mode = "direct"
	end
	apply_called = false
	flush_pending(dev)
end

-- About once a second. Over the receiver: notices that the keyboard went to sleep / woke up and
-- retries writes that were skipped while it was unreachable. Idle cost: one status poll.
function M.tick(dev)
	if relay then
		local ok, ready = pcall(royuan.relay_ready, dev)
		if not ok then
			ready = nil
		end
		if rf_offline then
			if ready == true then
				rf_mark(true)
			end
		elseif ready == false then
			tick_misses = tick_misses + 1
			if tick_misses >= 2 then
				tick_misses = 0
				rf_mark(false)
			end
		elseif ready == true then
			tick_misses = 0
		end
	end
	apply_wake()
	if pending ~= nil or pending_pic ~= nil then
		flush_pending(dev)
	end
end

-- The colours the keyboard stores for the keys (its user picture), to seed the per-key editor.
-- A buffer of 3 bytes per LED, or nil (not a per-key model, keyboard unreachable).
function M.read_direct(dev, zone_id)
	if layout == nil or leds == nil or zone_id ~= "keyboard" then
		return nil
	end
	local ok, kp = pcall(read_picture, dev)
	if not ok or kp == nil then
		return nil
	end
	local out = buffer.create(#leds * 3)
	for i, led in ipairs(leds) do
		local d = led.slot * 3
		for c = 1, 3 do
			buffer.writeu8(out, (i - 1) * 3 + c - 1, kp[d + c] or 0)
		end
	end
	return out
end

function M.render(dev, frame)
	apply_wake()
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

-- On exit only what lives in the keyboard's RAM is undone: realtime colour (mode 21 + 0x0E) is
-- replaced by the last state the user applied through the app (hardware effect, static colour or
-- the picture mode; the per-key picture itself is in flash and stays). Otherwise nothing is
-- written on shutdown.
function M.shutdown(dev)
	if device_mode == "screen" and restore ~= nil then
		if send_ledparam(dev, restore) then
			device_mode = "hw"
		end
	end
end

return M
