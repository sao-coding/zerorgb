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
-- Wired: the keyboard is busy writing its flash right after picture data; a readback sent at once
-- fails with ERROR_GEN_FAILURE (seen on hardware). Wait this long before reading back.
local WIRED_SETTLE_MS = 200
local REALTIME_FPS = 25
local RF_OFFLINE_RETRY_MS = 2000 -- after the receiver reported the keyboard unreachable, try again this late
-- Over 2.4 GHz the vendor app waits longer (vendor app facts): +800 ms after a mode change, 400 ms
-- after switching to realtime colour, 5 ms between picture frames.
local RF_MODE_EXTRA_MS = 800
local RF_REALTIME_SETTLE_MS = 400
local RF_FRAME_GAP_MS = 5
-- Wired: a 0x0E sent right after selecting mode 21 is dropped (seen on hardware: a static software
-- effect, which renders one frame only, left the keyboard dark).
local WIRED_REALTIME_SETTLE_MS = 150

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
local realtime_rgb = nil -- last realtime colour rendered (r * 65536 + g * 256 + b), re-sent by tick
-- What the user asked for last, so it can be written again when the keyboard wakes up and put
-- back when realtime colour (RAM only) ends. A picture lives in keyboard flash and stays on exit.
local want_kind = nil -- "hw" | "pic" | "realtime" | nil (nothing requested yet)
local base_kind = nil -- last request that is not realtime: "hw" | "pic" | nil
local want_state = nil -- the hw state of the last "hw" request
local want_pic = nil -- the picture of the last "pic" request
local burst_pic = nil -- picture whose changed keys (0x14) were just sent, readback due
local force_full = false -- the next upload skips the per-key path
local verify_pic = nil -- all frames of this picture were sent, the readback is due
local verify_rounds = 0
local unreadable_reads = 0 -- readbacks in a row that returned nothing
local full_fails = 0 -- uploads in a row whose readback never matched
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

local function picture_to_buffer(pic)
	if leds == nil then
		return nil
	end
	local out = buffer.create(#leds * 3)
	for i, led in ipairs(leds) do
		local d = led.slot * 3
		for c = 1, 3 do
			buffer.writeu8(out, (i - 1) * 3 + c - 1, pic[d + c] or 0)
		end
	end
	return out
end

local function sync_direct_cache()
	if zrgb.cache_direct == nil then
		return
	end
	if layout == nil or leds == nil or last_pic == nil then
		zrgb.cache_direct("keyboard", nil)
	else
		zrgb.cache_direct("keyboard", picture_to_buffer(last_pic))
	end
end

function M.init(dev, companions, settings)
	relay = royuan.DONGLE_PIDS[dev.pid] == true
	rf_offline = false
	rf_retry_at = 0
	last_direct = nil
	want_kind, base_kind, want_state, want_pic = nil, nil, nil, nil
	verify_pic, verify_rounds, unreadable_reads, full_fails = nil, 0, 0, 0
	burst_pic, force_full = nil, false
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
	sync_direct_cache()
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
local function tx(dev, packet, polls)
	if not relay then
		dev:send_feature(packet)
		return true, nil
	end
	if rf_blocked() then
		return false
	end
	local ok, ack = royuan.relay_set(dev, zrgb.sleep, packet, polls)
	rf_mark(ok)
	return ok, ack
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
	zrgb.sleep(relay and RF_REALTIME_SETTLE_MS or WIRED_REALTIME_SETTLE_MS)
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

-- ---- picture write -------------------------------------------------------------------------
-- A picture upload is 7 SET_USERPIC frames. Over the receiver every frame is acknowledged (the
-- drained reply echoes 0x0C and the frame number): a missing / wrong ack re-sends that frame, up to
-- PIC_FRAME_TRIES times. After the frames the picture is read back (GET_USERPIC) and only frames
-- that differ are sent again; the picture mode is selected and `last_pic` recorded only when the
-- readback matches. Over the receiver the readback is its own pass (call budget), about a second
-- after the frames, which is also the settle time the flash needs; wired it follows at once.
local PIC_FRAME_TRIES = 3
local PIC_FRAME_ACK_POLLS = 5
local PIC_VERIFY_ROUNDS = 3 -- readback + repair rounds per upload
local PIC_TRUST_AFTER = 2 -- uploads in a row whose readback never matched: stop rewriting flash, trust the acks

local st_frames, st_retries, st_unacked, st_started = 0, 0, 0, 0 -- per upload, for the log

-- Sends SET_USERPIC frame `idx` (0..6) and, over the receiver, makes sure it was acknowledged.
-- Returns false when the keyboard is unreachable, else true.
local function send_frame(dev, packet, idx)
	for attempt = 1, PIC_FRAME_TRIES do
		local ok, ack = tx(dev, packet, PIC_FRAME_ACK_POLLS)
		if not ok then
			return false
		end
		st_frames = st_frames + 1
		if not relay or royuan.userpic_ack_ok(ack, idx) then
			return true
		end
		if attempt < PIC_FRAME_TRIES then
			st_retries = st_retries + 1
		else
			st_unacked = st_unacked + 1 -- left to the readback
		end
	end
	return true
end

local function pic_chunk_differs(a, b, frame)
	for i = frame * 56 + 1, frame * 56 + 56 do
		if (a[i] or 0) ~= (b[i] or 0) then
			return true
		end
	end
	return false
end

local function send_pic_frames(dev, pic, only)
	local frames = royuan.userpic_frames(pic, algo)
	for i, p in ipairs(frames) do
		local idx = i - 1
		if only == nil or only[idx] then
			if not send_frame(dev, p, idx) then
				return false
			end
			zrgb.sleep(relay and RF_FRAME_GAP_MS or FRAME_GAP_MS)
		end
	end
	return true
end

local function pic_failed()
	-- keyboard unreachable, possibly half written: nothing is known about its picture now
	burst_pic = nil
	last_pic = nil
	kbd_checked = false
	verify_pic = nil
	verify_rounds = 0
	sync_direct_cache()
end

-- The readback matched (or is trusted): record it and select the picture mode.
local function pic_accept(dev, pic, how, keep_mode)
	last_pic_at = zrgb.clock() -- the 2 s flash spacing counts from the end of the upload
	last_pic = pic
	kbd_checked = true
	verify_pic = nil
	verify_rounds = 0
	unreadable_reads = 0
	full_fails = 0
	sync_direct_cache()
	local selected
	if keep_mode then
		-- per key edits: select the picture mode only when the keyboard is not in it already
		selected = device_mode == "pic" or ensure_picture_mode(dev)
	else
		selected = send_ledparam(dev, royuan.userpic_select_packet(algo))
	end
	if selected then
		device_mode = "pic"
		last_sent = nil
		wake_pending = false
	else
		pending_pic = pic -- the picture is written, the mode select is retried
	end
	zrgb.log(
		"royuan-keyboard: picture written: "
			.. st_frames .. (keep_mode and " keys (0x14), " or " frames, ") .. st_retries .. " re-sent, " .. st_unacked .. " unacked, readback "
			.. how .. ", mode " .. (selected and "selected" or "pending") .. ", "
			.. math.floor(zrgb.clock() - st_started) .. " ms"
	)
end

-- One readback of the picture just written. Returns true when the upload is finished (accepted or
-- failed for good), false when it continues in the next pass.
local function verify_upload(dev, pic)
	local ok, kp = pcall(read_picture, dev)
	if not ok then
		kp = nil
	end
	if kp ~= nil and not royuan.same_picture(pic, kp) and not relay then
		-- wired: the flash may need a moment, look again before rewriting anything
		zrgb.sleep(300)
		local ok2, kp2 = pcall(read_picture, dev)
		if ok2 and kp2 ~= nil then
			kp = kp2
		end
	end
	if kp == nil then
		unreadable_reads = unreadable_reads + 1
		if unreadable_reads >= 2 and not rf_blocked() then
			pic_accept(dev, pic, "unavailable (acks trusted)")
			return true
		end
		pending_pic = pic
		return false
	end
	unreadable_reads = 0
	if royuan.same_picture(pic, kp) then
		pic_accept(dev, pic, "matches")
		return true
	end
	local differ, n = {}, 0
	for fr = 0, 6 do
		if pic_chunk_differs(pic, kp, fr) then
			differ[fr] = true
			n = n + 1
		end
	end
	if verify_rounds >= PIC_VERIFY_ROUNDS then
		full_fails = full_fails + 1
		zrgb.log("royuan-keyboard: picture readback still differs in " .. n .. " frame(s) after " .. verify_rounds .. " repair rounds")
		verify_pic = nil
		verify_rounds = 0
		if full_fails >= PIC_TRUST_AFTER then
			pic_accept(dev, pic, "never matched (acks trusted)")
		else
			last_pic = nil -- unknown content; the next upload starts over
			sync_direct_cache()
			pending_pic = pic
		end
		return true
	end
	verify_rounds = verify_rounds + 1
	zrgb.log("royuan-keyboard: readback differs in " .. n .. " frame(s), rewriting only those (round " .. verify_rounds .. ")")
	if not send_pic_frames(dev, pic, differ) then
		pic_failed()
		pending_pic = pic
		return true
	end
	pending_pic = pic
	return false
end

-- ---- per key edits (SET_USERPIC_SIMPLE) -----------------------------------------------------
-- When the new picture differs from the keyboard's cached picture in at most KEY_BURST_MAX keys,
-- one 0x14 per changed key is sent (never acknowledged, so no ack wait; the relay gap stays), then
-- one readback confirms and updates the cache. More keys, or a readback that disagrees: the full
-- acked 0x0C upload. No 2 s spacing for these (an edit arriving meanwhile just replaces the pending
-- picture; it is looked at after the readback).
local KEY_BURST_MAX = 12

local function burst_send(dev, pic, slots)
	st_frames, st_retries, st_unacked, st_started = 0, 0, 0, zrgb.clock()
	for _, s in ipairs(slots) do
		local o = s * 3
		local packet = royuan.userpic_simple_packet(s, pic[o + 1] or 0, pic[o + 2] or 0, pic[o + 3] or 0, algo)
		if not tx(dev, packet, 0) then
			return false
		end
		st_frames = st_frames + 1
		zrgb.sleep(relay and RF_FRAME_GAP_MS or FRAME_GAP_MS)
	end
	return true
end

local function write_picture(dev, pic)
	want_kind, base_kind, want_pic = "pic", "pic", pic
	if burst_pic ~= nil then
		-- Per key edits were sent: read the picture back before anything else is decided.
		if rf_blocked() then
			pending_pic = pic
			return
		end
		local ok, kp = pcall(read_picture, dev)
		local sent = burst_pic
		burst_pic = nil
		if not ok or kp == nil then
			zrgb.log("royuan-keyboard: per key readback failed, uploading the whole picture")
			last_pic, kbd_checked, force_full = nil, false, true
			sync_direct_cache()
			pending_pic = pic
			return
		end
		last_pic, kbd_checked = kp, true
		sync_direct_cache()
		if royuan.same_picture(pic, kp) then
			pending_pic = nil
			pic_accept(dev, pic, "matches", true)
			return
		end
		if not royuan.same_picture(sent, kp) then
			zrgb.log("royuan-keyboard: per key readback disagrees, uploading the whole picture")
			force_full = true
		end
		if relay then
			pending_pic = pic -- the next step is its own pass (call budget)
			return
		end
	end

	if verify_pic ~= nil and not royuan.same_picture(verify_pic, pic) then
		verify_pic = nil -- a newer picture replaces the one being verified
		verify_rounds = 0
	end
	if verify_pic == nil and royuan.same_picture(pic, last_pic) then
		pending_pic = nil
		if device_mode ~= "pic" and not ensure_picture_mode(dev) then
			pending_pic = pic -- retried by the next pass
		end
		return
	end
	if verify_pic == nil and not kbd_checked then
		-- The keyboard's picture is not cached yet (edit before the first tick, or after a wake).
		if rf_blocked() then
			pending_pic = pic
			return
		end
		local ok, kp = pcall(read_picture, dev)
		if ok and kp ~= nil then
			kbd_checked = true
			last_pic = kp
			sync_direct_cache()
			if royuan.same_picture(pic, kp) then
				zrgb.log("royuan-keyboard: the keyboard already holds this picture, flash not written")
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
	if not force_full and verify_pic == nil and last_pic ~= nil and kbd_checked then
		local slots = royuan.picture_diff_slots(pic, last_pic)
		if #slots > 0 and #slots <= KEY_BURST_MAX then
			if rf_blocked() then
				pending_pic = pic
				return
			end
			pending_pic = nil
			if not burst_send(dev, pic, slots) then
				pic_failed()
				burst_pic = nil
				pending_pic = pic
				return
			end
			burst_pic = pic
			if relay then
				pending_pic = pic -- the readback is the next pass
				return
			end
			zrgb.sleep(WIRED_SETTLE_MS)
			write_picture(dev, pic) -- wired: confirm now
			return
		end
	end
	if verify_pic ~= nil then
		-- All frames are out: read the picture back (and repair) before anything is recorded.
		if rf_blocked() then
			pending_pic = pic
			return
		end
		verify_upload(dev, pic)
		return
	end
	-- Leading edge: the first picture goes out at once; a later one at least PIC_INTERVAL after the
	-- previous write started (flash), the newest request wins in between.
	if not force_full and last_pic_at ~= nil and zrgb.clock() - last_pic_at < MIN_PICTURE_INTERVAL_MS then
		pending_pic = pic
		return
	end
	if rf_blocked() then
		pending_pic = pic
		return
	end
	pending_pic = nil
	force_full = false
	last_pic_at = zrgb.clock()
	st_frames, st_retries, st_unacked, st_started = 0, 0, 0, last_pic_at
	if not send_pic_frames(dev, pic, nil) then
		pic_failed()
		pending_pic = pic
		return
	end
	verify_pic = pic
	verify_rounds = 0
	if relay then
		pending_pic = pic -- the readback is the next pass
		return
	end
	repeat
		zrgb.sleep(WIRED_SETTLE_MS) -- wired: each readback / repair round after the flash settles
	until verify_upload(dev, pic)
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
	sync_direct_cache()
	verify_pic = nil
	verify_rounds = 0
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
	-- Static software effects render one frame only: keep the realtime colour applied (wired: re-send
	-- it, a dropped 0x0E would leave the keys dark; receiver: only when the last send failed).
	if sw_mode == "realtime" and device_mode == "screen" and realtime_rgb ~= nil and not rf_blocked() then
		local c = realtime_rgb
		local packet = royuan.direct_packet(c // 65536, (c // 256) % 256, c % 256, algo)
		if relay then
			if c ~= last_direct and tx(dev, packet) then
				last_direct = c
			end
		else
			pcall(function()
				dev:send_feature(packet)
			end)
		end
	end
	apply_wake()
	-- Read the keyboard's picture once after start / wake and keep it as the cache the writes are
	-- compared with (so an edit does not have to read first).
	if layout ~= nil and (sw_mode == "direct" or want_kind == "pic")
		and not kbd_checked and last_pic == nil and verify_pic == nil
		and not rf_blocked() and not (relay and rf_offline) then
		local ok, kp = pcall(read_picture, dev)
		if ok and kp ~= nil then
			last_pic = kp
			kbd_checked = true
			sync_direct_cache()
			return -- (the reads took a while; a pending write follows next tick)
		elseif not (relay and rf_offline) then
			kbd_checked = true -- unreadable: do not try again every second
		end
	end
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
	if last_pic ~= nil then
		return picture_to_buffer(last_pic)
	end
	local ok, kp = pcall(read_picture, dev)
	if not ok or kp == nil then
		return nil
	end
	last_pic = kp
	kbd_checked = true
	sync_direct_cache()
	return picture_to_buffer(kp)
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
		realtime_rgb = r * 65536 + g * 256 + b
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
