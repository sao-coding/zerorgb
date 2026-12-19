-- zerorgb plugin for Logitech HID++ 2.0 keyboards with per-key lighting (feature 0x8081) behind
-- a LIGHTSPEED receiver. Protocol ported from OpenRGB
-- (Controllers/LogitechController/LogitechHIDPP20Controller, GPL-2.0-or-later), commit 672e0667.
-- Function names in the comments refer to that code. See README.md and NOTICE.

local M = {}

------------------------------------------------------------------------------------------
-- Protocol constants
------------------------------------------------------------------------------------------

local REPORT_LONG = 0x11 -- 20-byte HID++ long report: id, device index, feature index, fn|sw, 16 data
local LONG_LEN = 20
-- Software id in the low nibble of byte 3. Answers carry it back, which is how ours are told
-- apart from the vendor app's (G HUB uses others) on the shared receiver.
local SW_ID = 0x0D

local FEAT_ROOT = 0x00 -- IRoot is always at index 0
local FEATURE_SET = 0x0001
local DEVICE_NAME = 0x0005
local DISABLE_KEYS = 0x4522
local RGB_EFFECTS = 0x8071
local PER_KEY = 0x8081
local ONBOARD_PROFILES = 0x8100
local PROFILE_MANAGEMENT = 0x8101

-- 0x8071 functions
local FN_FX_INFO = 0x00
local FN_FX_SET_EFFECT = 0x10
local FN_FX_SW_CONTROL = 0x50
local FN_FX_POWER_MODE = 0x80

-- 0x8081 functions
local FN_PK_INFO = 0x00
local FN_PK_INDIVIDUAL = 0x10 -- [zone, R, G, B] x 4
local FN_PK_RANGE = 0x50 -- [first, last, R, G, B] x 3
local FN_PK_SINGLE_VALUE = 0x60 -- [R, G, B, zone x 13]
local FN_PK_FRAME_END = 0x70

local ERR_BUSY = 0x08

-- Pacing (OpenRGB HIDPP20_PERKEY_*): at most WINDOW writes in flight before their ACKs.
local WINDOW = 8
local ACK_WAIT_MS = 60
local TAIL_MS = 250
local BUSY_POLL_MS = 10

------------------------------------------------------------------------------------------
-- Key layout
------------------------------------------------------------------------------------------

-- Per-key zone ids follow Solaar's KEYCODES (zone = USB HID usage - 3 for most keys). One entry
-- per key of a tenkeyless board in row-major order, with its rectangle in key units (1 = one
-- standard key) for the per-key editor. `only` marks keys of one physical layout: the firmware
-- reports the ANSI backslash (46) and the ISO keys (47, 97) on every board.
local function key(z, name, x, y, w, only, h)
	return { z = z, name = name, x = x, y = y, w = w or 1, h = h or 1, only = only }
end
local KEYS = {
	key(38, "Esc", 0, 0),
	key(55, "F1", 2, 0), key(56, "F2", 3, 0), key(57, "F3", 4, 0), key(58, "F4", 5, 0),
	key(59, "F5", 6.5, 0), key(60, "F6", 7.5, 0), key(61, "F7", 8.5, 0), key(62, "F8", 9.5, 0),
	key(63, "F9", 11, 0), key(64, "F10", 12, 0), key(65, "F11", 13, 0), key(66, "F12", 14, 0),
	key(67, "PrtSc", 15.25, 0), key(68, "ScrLk", 16.25, 0), key(69, "Pause", 17.25, 0),

	key(50, "`", 0, 1.5), key(27, "1", 1, 1.5), key(28, "2", 2, 1.5), key(29, "3", 3, 1.5),
	key(30, "4", 4, 1.5), key(31, "5", 5, 1.5), key(32, "6", 6, 1.5), key(33, "7", 7, 1.5),
	key(34, "8", 8, 1.5), key(35, "9", 9, 1.5), key(36, "0", 10, 1.5), key(42, "-", 11, 1.5),
	key(43, "=", 12, 1.5), key(39, "Backspace", 13, 1.5, 2),
	key(70, "Ins", 15.25, 1.5), key(71, "Home", 16.25, 1.5), key(72, "PgUp", 17.25, 1.5),

	key(40, "Tab", 0, 2.5, 1.5), key(17, "Q", 1.5, 2.5), key(23, "W", 2.5, 2.5), key(5, "E", 3.5, 2.5),
	key(18, "R", 4.5, 2.5), key(20, "T", 5.5, 2.5), key(25, "Y", 6.5, 2.5), key(21, "U", 7.5, 2.5),
	key(9, "I", 8.5, 2.5), key(15, "O", 9.5, 2.5), key(16, "P", 10.5, 2.5), key(44, "[", 11.5, 2.5),
	key(45, "]", 12.5, 2.5), key(46, "\\", 13.5, 2.5, 1.5, "ansi"),
	key(37, "Enter", 13.75, 2.5, 1.25, "iso", 2),
	key(73, "Del", 15.25, 2.5), key(74, "End", 16.25, 2.5), key(75, "PgDn", 17.25, 2.5),

	key(54, "Caps Lock", 0, 3.5, 1.75), key(1, "A", 1.75, 3.5), key(19, "S", 2.75, 3.5),
	key(4, "D", 3.75, 3.5), key(6, "F", 4.75, 3.5), key(7, "G", 5.75, 3.5), key(8, "H", 6.75, 3.5),
	key(10, "J", 7.75, 3.5), key(11, "K", 8.75, 3.5), key(12, "L", 9.75, 3.5), key(48, ";", 10.75, 3.5),
	key(49, "'", 11.75, 3.5), key(47, "#", 12.75, 3.5, 1, "iso"),
	key(37, "Enter", 12.75, 3.5, 2.25, "ansi"),

	key(105, "Shift", 0, 4.5, 2.25, "ansi"), key(105, "Shift", 0, 4.5, 1.25, "iso"),
	key(97, "\\", 1.25, 4.5, 1, "iso"),
	key(26, "Z", 2.25, 4.5), key(24, "X", 3.25, 4.5), key(3, "C", 4.25, 4.5), key(22, "V", 5.25, 4.5),
	key(2, "B", 6.25, 4.5), key(14, "N", 7.25, 4.5), key(13, "M", 8.25, 4.5), key(51, ",", 9.25, 4.5),
	key(52, ".", 10.25, 4.5), key(53, "/", 11.25, 4.5), key(109, "Shift", 12.25, 4.5, 2.75),
	key(79, "Up", 16.25, 4.5),

	key(104, "Ctrl", 0, 5.5, 1.25), key(107, "Win", 1.25, 5.5, 1.25), key(106, "Alt", 2.5, 5.5, 1.25),
	key(41, "Space", 3.75, 5.5, 6.25), key(110, "Alt", 10, 5.5, 1.25), key(111, "Fn", 11.25, 5.5, 1.25),
	key(98, "Menu", 12.5, 5.5, 1.25), key(108, "Ctrl", 13.75, 5.5, 1.25),
	key(77, "Left", 15.25, 5.5), key(78, "Down", 16.25, 5.5), key(76, "Right", 17.25, 5.5),
}

-- Zones a keyboard may report that are no physical key (OpenRGB: "known-but-unstuffed").
local UNSTUFFED = { [99] = true, [100] = true, [101] = true, [102] = true, [103] = true }

------------------------------------------------------------------------------------------
-- State (one Luau VM per device)
------------------------------------------------------------------------------------------

local idx = 1 -- receiver slot of the keyboard
local feat = {} -- feature id -> feature index (0 = absent)
local clusters = {} -- 0x8071 clusters: { index, static_effect }
local effect_cards = nil -- { t0, t1 } template bytes when GetEffectSpecificInfo answers

local key_zones = {} -- LED i of the "keys" zone -> zone id
local extras = {} -- zone ids of the "extras" zone, in LED order
local all_zones = {} -- every zone id we drive

local desired = {} -- zone id -> 0xRRGGBB
local sent = {} -- zone id -> 0xRRGGBB last committed (nil = unknown)
local needs_prep = false
local needs_upgrade = false

local out = buffer.create(LONG_LEN)

-- Sleep handling: a wireless keyboard that sleeps (or is switched off) answers nothing. Then the
-- plugin stops streaming and only pings it every WAKE_POLL_MS until it answers again.
local WAKE_POLL_MS = 2000
local heard = false -- any report from the keyboard since the last reset
local asleep = false
local next_ping = 0

------------------------------------------------------------------------------------------
-- Transport
------------------------------------------------------------------------------------------

local function send(dev, feat_idx, fn, data)
	buffer.fill(out, 0, 0)
	buffer.writeu8(out, 0, REPORT_LONG)
	buffer.writeu8(out, 1, idx)
	buffer.writeu8(out, 2, feat_idx)
	buffer.writeu8(out, 3, bit32.bor(fn, SW_ID))
	if data then
		for i = 1, math.min(#data, 16) do
			buffer.writeu8(out, 3 + i, data[i])
		end
	end
	dev:write(out)
end

-- Read one report of our device index, or nil on timeout.
local function read_msg(dev, timeout_ms)
	local deadline = zrgb.clock() + timeout_ms
	while true do
		local left = math.max(0, math.floor(deadline - zrgb.clock()))
		local r = dev:read(64, left)
		if r == nil then
			return nil
		end
		if buffer.len(r) >= 6 and buffer.readu8(r, 0) == REPORT_LONG and buffer.readu8(r, 1) == idx then
			heard = true
			return r
		end
		if left == 0 then
			return nil
		end
	end
end

-- One acknowledged call (SendAcked). Returns the answer, or nil and an error code / "timeout".
-- Answers that are not ours (other software ids, events) are skipped.
local function request(dev, feat_idx, fn, data, timeout_ms)
	send(dev, feat_idx, fn, data)
	local want = bit32.bor(fn, SW_ID)
	local deadline = zrgb.clock() + (timeout_ms or 300)
	while zrgb.clock() < deadline do
		local r = read_msg(dev, math.max(1, deadline - zrgb.clock()))
		if r == nil then
			break
		end
		local f, s = buffer.readu8(r, 2), buffer.readu8(r, 3)
		if f == feat_idx and s == want then
			return r
		end
		if f == 0xFF and s == feat_idx and buffer.readu8(r, 4) == want then
			return nil, buffer.readu8(r, 5)
		end
	end
	return nil, "timeout"
end

local function drain(dev)
	for _ = 1, 32 do
		if dev:read(64, 0) == nil then
			return
		end
	end
end

------------------------------------------------------------------------------------------
-- Discovery
------------------------------------------------------------------------------------------

-- IRoot.GetFeature: feature id -> index (0 = absent), nil = no answer.
local function feature_index(dev, id)
	local r = request(dev, FEAT_ROOT, 0x00, { bit32.rshift(id, 8), bit32.band(id, 0xFF) })
	if r == nil then
		return nil
	end
	return buffer.readu8(r, 4)
end

local function read_name(dev)
	local fi = feat[DEVICE_NAME]
	if fi == 0 then
		return nil
	end
	local r = request(dev, fi, 0x00)
	if r == nil then
		return nil
	end
	local n = buffer.readu8(r, 4)
	local chars = {}
	while #chars < n do
		local c = request(dev, fi, 0x10, { #chars })
		if c == nil then
			break
		end
		for i = 4, 19 do
			local b = buffer.readu8(c, i)
			if #chars >= n or b == 0 then
				break
			end
			chars[#chars + 1] = string.char(b)
		end
		if buffer.readu8(c, 4) == 0 then
			break
		end
	end
	return table.concat(chars)
end

-- DiscoverRGBEffects (0x8071 only): clusters and the index of their Static (0x0001) effect.
local function discover_clusters(dev)
	clusters = {}
	local fi = feat[RGB_EFFECTS]
	local r = request(dev, fi, FN_FX_INFO, { 0xFF, 0xFF, 0x00 })
	if r == nil then
		return
	end
	local count = buffer.readu8(r, 6)
	for c = 0, count - 1 do
		local ci = request(dev, fi, FN_FX_INFO, { c, 0xFF })
		if ci then
			local cl = { index = c, static_effect = nil, effect_count = buffer.readu8(ci, 8) }
			for j = 0, cl.effect_count - 1 do
				local ei = request(dev, fi, FN_FX_INFO, { c, j, 0, 0 })
				if ei and buffer.readu16(ei, 6) == 0x0100 then -- id 0x0001, big endian
					cl.static_effect = j
				end
			end
			clusters[#clusters + 1] = cl
		end
	end
	-- DiscoverEffectCards: GetEffectSpecificInfo answers only on boards with effect cards.
	local card = request(dev, fi, FN_FX_INFO, { 0xFF, 0x00, 0x01, 0x00, 0x01 })
	if card then
		effect_cards = { buffer.readu8(card, 14), buffer.readu8(card, 15) }
	end
end

-- DiscoverPerKeyZones: three 112-bit pages, zone = page * 112 + bit (zone 0 unused).
local function discover_zones(dev)
	local ids = {}
	for page = 0, 2 do
		local r = request(dev, feat[PER_KEY], FN_PK_INFO, { 0x00, page, 0x00 })
		if r then
			for bit = (page == 0 and 1 or 0), 111 do
				local byte = buffer.readu8(r, 6 + bit // 8)
				local zone = page * 112 + bit
				if bit32.band(byte, bit32.lshift(1, bit % 8)) ~= 0 and zone <= 255 then
					ids[#ids + 1] = zone
				end
			end
		end
	end
	return ids
end

------------------------------------------------------------------------------------------
-- Per-key frames
------------------------------------------------------------------------------------------

local inflight = 0
local fail_reason = nil -- why the current frame failed, for the log
local rejected = 0 -- per-key writes answered with an error in the current frame

-- Read answers until one of ours for a per-key write arrives (or the timeout).
local function take_ack(dev, timeout_ms)
	local pk = feat[PER_KEY]
	local deadline = zrgb.clock() + timeout_ms
	while zrgb.clock() < deadline do
		local r = read_msg(dev, math.max(1, deadline - zrgb.clock()))
		if r == nil then
			fail_reason = string.format("no ACK within %d ms (%d writes in flight)", timeout_ms, inflight)
			return false
		end
		local f, s = buffer.readu8(r, 2), buffer.readu8(r, 3)
		if f == pk and bit32.band(s, 0x0F) == SW_ID and bit32.band(s, 0xF0) ~= FN_PK_FRAME_END then
			inflight -= 1
			return true
		end
		local es = buffer.readu8(r, 4)
		if f == 0xFF and s == pk and bit32.band(es, 0x0F) == SW_ID and bit32.band(es, 0xF0) ~= FN_PK_FRAME_END then
			inflight -= 1 -- rejected write: answered, nothing committed
			rejected += 1
			fail_reason = string.format("write fn%d rejected with error 0x%02X", bit32.rshift(es, 4), buffer.readu8(r, 5))
			return true
		end
	end
	return false
end

-- SendPerKeyData: pipelined, at most WINDOW unacknowledged writes.
local function pk_write(dev, fn, data)
	while inflight >= WINDOW do
		if not take_ack(dev, ACK_WAIT_MS) then
			return false
		end
	end
	send(dev, feat[PER_KEY], fn, data)
	inflight += 1
	return true
end

-- PerKeyFrameEnd: collect the remaining ACKs, then commit; BUSY means "not yet", poll again.
local function frame_end(dev)
	local deadline = zrgb.clock() + TAIL_MS
	while inflight > 0 and zrgb.clock() < deadline do
		if not take_ack(dev, math.min(25, math.max(1, deadline - zrgb.clock()))) then
			break
		end
	end
	inflight = 0
	local pk = feat[PER_KEY]
	local want = bit32.bor(FN_PK_FRAME_END, SW_ID)
	send(dev, pk, FN_PK_FRAME_END, nil)
	deadline = zrgb.clock() + TAIL_MS
	local busy = 0
	while zrgb.clock() < deadline do
		local r = read_msg(dev, math.max(1, deadline - zrgb.clock()))
		if r == nil then
			fail_reason = string.format("no FrameEnd answer (%d BUSY before)", busy)
			return false
		end
		local f, s = buffer.readu8(r, 2), buffer.readu8(r, 3)
		if f == pk and s == want then
			return true
		end
		if f == 0xFF and s == pk and buffer.readu8(r, 4) == want then
			if buffer.readu8(r, 5) ~= ERR_BUSY then
				fail_reason = string.format("FrameEnd error 0x%02X", buffer.readu8(r, 5))
				return false
			end
			busy += 1
			zrgb.sleep(BUSY_POLL_MS)
			send(dev, pk, FN_PK_FRAME_END, nil)
		end
	end
	fail_reason = string.format("FrameEnd still BUSY after %d ms (%d polls)", TAIL_MS, busy)
	return false
end

-- A lost frame is logged at most once a minute, with how many were lost since the last line.
local failures, last_fail_log = 0, -math.huge
local function log_failure(reason)
	failures += 1
	local now = zrgb.clock()
	if now - last_fail_log >= 60000 then
		zrgb.log(string.format("per-key frame not acknowledged (%s); %d lost since the last report, every key is resent", reason, failures))
		failures, last_fail_log = 0, now
	end
end

-- Encode the zones whose colour changed (DeviceUpdateLEDs): same-colour runs of 3+ as ranges,
-- other same-colour keys as single-value lists, lone colours as individual entries.
local function flush(dev, full)
	local by_color = {}
	local colors = {}
	for _, z in ipairs(all_zones) do
		local c = desired[z]
		if c ~= nil and (full or sent[z] ~= c) then
			local list = by_color[c]
			if list == nil then
				list = {}
				by_color[c] = list
				colors[#colors + 1] = c
			end
			list[#list + 1] = z
		end
	end
	if #colors == 0 then
		return true
	end

	drain(dev)
	inflight = 0
	fail_reason = nil
	rejected = 0
	heard = false
	local ok = true
	local singles = {}
	for _, c in ipairs(colors) do
		local r, g, b = bit32.rshift(c, 16), bit32.band(bit32.rshift(c, 8), 0xFF), bit32.band(c, 0xFF)
		local list = by_color[c]
		if #list == 1 then
			singles[#singles + 1] = { list[1], r, g, b }
		else
			table.sort(list)
			local ranges, scattered = {}, {}
			local start = 1
			for i = 2, #list + 1 do
				if i > #list or list[i] ~= list[i - 1] + 1 then
					if i - start >= 3 then
						ranges[#ranges + 1] = { list[start], list[i - 1] }
					else
						for j = start, i - 1 do
							scattered[#scattered + 1] = list[j]
						end
					end
					start = i
				end
			end
			for i = 1, #ranges, 3 do
				local data = {}
				for j = i, math.min(i + 2, #ranges) do
					local n = #data
					data[n + 1], data[n + 2], data[n + 3], data[n + 4], data[n + 5] =
						ranges[j][1], ranges[j][2], r, g, b
				end
				ok = ok and pk_write(dev, FN_PK_RANGE, data)
			end
			for i = 1, #scattered, 13 do
				local data = { r, g, b }
				for j = i, math.min(i + 12, #scattered) do
					data[#data + 1] = scattered[j]
				end
				ok = ok and pk_write(dev, FN_PK_SINGLE_VALUE, data)
			end
		end
	end
	for i = 1, #singles, 4 do
		local data = {}
		for j = i, math.min(i + 3, #singles) do
			local s = singles[j]
			local n = #data
			data[n + 1], data[n + 2], data[n + 3], data[n + 4] = s[1], s[2], s[3], s[4]
		end
		ok = ok and pk_write(dev, FN_PK_INDIVIDUAL, data)
	end

	if ok and frame_end(dev) and rejected == 0 then
		for _, c in ipairs(colors) do
			for _, z in ipairs(by_color[c]) do
				sent[z] = c
			end
		end
		return true
	end
	sent = {} -- unknown what landed: resend everything next time
	if not heard then
		asleep = true
		next_ping = zrgb.clock() + WAKE_POLL_MS
		zrgb.log("keyboard does not answer (asleep or switched off); streaming paused until it answers")
		return false
	end
	log_failure(fail_reason or "a write could not be queued")
	return false
end

-- First paint after the claim (DeviceUpdateLEDs prep, once per claim). Picks the variant the
-- way OpenRGB does: keyboard family (0x4522), observed prep (effect cards), else a static-black
-- primer per cluster.
local function prep(dev)
	local fi = feat[RGB_EFFECTS]
	if feat[DISABLE_KEYS] ~= 0 then
		for _, cl in ipairs(clusters) do
			request(dev, fi, FN_FX_SET_EFFECT, { cl.index, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01 })
		end
		local first = all_zones[1]
		if first then
			drain(dev)
			inflight = 0
			pk_write(dev, FN_PK_INDIVIDUAL, { first, 0, 0, 0 })
			frame_end(dev)
		end
	elseif effect_cards then
		request(dev, fi, FN_FX_SET_EFFECT, { 0xFF, 0x02, 0, 0, 0, 0, 0, 0, effect_cards[1], effect_cards[2], 0, 0, 0x01 })
		local n = 0
		if clusters[1] then
			n = clusters[1].effect_count or 0
		end
		request(dev, fi, FN_FX_SET_EFFECT, { 0xFF, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01 })
	else
		for _, cl in ipairs(clusters) do
			if cl.static_effect then
				request(dev, fi, FN_FX_SET_EFFECT, { cl.index, cl.static_effect, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01 })
			end
		end
	end
end

-- ClaimSWControlIfNeeded (0x8071 path) without the power-timer writes. Returns false when the
-- keyboard did not accept SetSWControl.
local function claim(dev)
	local fi = feat[RGB_EFFECTS]
	-- Effect engine keeps rendering until our first frame replaces it (flags 6, see paint()).
	local r, e = request(dev, fi, FN_FX_SW_CONTROL, { 0x01, 0x03, 0x06 })
	if r == nil then
		return false, e
	end
	if feat[DISABLE_KEYS] ~= 0 then
		request(dev, feat[DISABLE_KEYS], 0x30)
		request(dev, feat[DISABLE_KEYS], 0x10)
	end
	request(dev, fi, FN_FX_POWER_MODE, { 0x01, 0x01 })
	-- SetHostMode: onboard profiles off while we drive the lighting.
	if feat[PROFILE_MANAGEMENT] ~= 0 then
		request(dev, feat[PROFILE_MANAGEMENT], 0x60, { 0x05 })
	elseif feat[ONBOARD_PROFILES] ~= 0 then
		request(dev, feat[ONBOARD_PROFILES], 0x10, { 0x02 })
	end
	needs_prep = true
	needs_upgrade = true
	sent = {}
	return true
end

-- While asleep: one IRoot ping every WAKE_POLL_MS. When the keyboard answers again it has
-- dropped our SW control, so claim it again; the next paint resends every key.
local function still_asleep(dev)
	if zrgb.clock() < next_ping then
		return true
	end
	next_ping = zrgb.clock() + WAKE_POLL_MS
	drain(dev)
	if feature_index(dev, FEATURE_SET) == nil or not claim(dev) then
		return true
	end
	asleep = false
	zrgb.log("keyboard answers again; lighting control taken back")
	return false
end

local function paint(dev)
	if asleep and still_asleep(dev) then
		return
	end
	local full = false
	if needs_prep then
		prep(dev)
		needs_prep = false
		full = true
	end
	local ok = flush(dev, full)
	if ok and needs_upgrade then
		-- UpgradeSwControlAfterFirstPaint: per-key now masks the zone layer, hand power
		-- management back to the firmware (flags 6 -> 5).
		request(dev, feat[RGB_EFFECTS], FN_FX_SW_CONTROL, { 0x01, 0x03, 0x05 })
		needs_upgrade = false
	end
end

------------------------------------------------------------------------------------------
-- Module
------------------------------------------------------------------------------------------

function M.probe(dev, _companions, settings)
	drain(dev)

	-- The keyboard sits in one of the receiver's six slots; the first one whose IRoot answers.
	-- IRoot answers do not echo the feature id, so every write must be a request that takes
	-- its own answer: a late answer to an earlier write would shift all later lookups by one.
	-- Col01 (short reports) rejects the long write itself: not the HID++ long collection.
	local found = false
	for slot = 1, 6 do
		idx = slot
		local ok, fi = pcall(feature_index, dev, FEATURE_SET)
		if not ok then
			return nil
		end
		if fi then
			found = true
			break
		end
	end
	if not found then
		zrgb.log("no paired device answered (keyboard off or asleep?)")
		return nil
	end

	for _, id in ipairs({ DEVICE_NAME, DISABLE_KEYS, RGB_EFFECTS, PER_KEY, ONBOARD_PROFILES, PROFILE_MANAGEMENT }) do
		feat[id] = feature_index(dev, id) or 0
	end
	if feat[PER_KEY] == 0 or feat[RGB_EFFECTS] == 0 then
		zrgb.log("device has no 0x8081 per-key lighting with 0x8071; not supported")
		return nil
	end

	local name = read_name(dev) or "Logitech keyboard"
	discover_clusters(dev)
	local ids = discover_zones(dev)
	if #ids == 0 then
		return nil
	end

	local reported = {}
	for _, z in ipairs(ids) do
		reported[z] = true
	end
	settings = settings or {}
	local layout = settings.layout == "iso" and "iso" or "ansi"
	key_zones, extras, all_zones = {}, {}, {}
	local info = {}
	local is_key = {} -- every key of either layout: never part of "extras"
	for _, k in ipairs(KEYS) do
		is_key[k.z] = true
		if reported[k.z] and (k.only == nil or k.only == layout) then
			key_zones[#key_zones + 1] = k.z
			info[#info + 1] = { name = k.name, x = k.x, y = k.y, w = k.w, h = k.h }
			all_zones[#all_zones + 1] = k.z
		end
	end
	for _, z in ipairs(ids) do
		if not is_key[z] and not UNSTUFFED[z] then
			extras[#extras + 1] = z
			all_zones[#all_zones + 1] = z
		end
	end

	zrgb.log(string.format(
		"slot=%d name=%q 8071=0x%02X 8081=0x%02X 4522=0x%02X 8100=0x%02X 8101=0x%02X clusters=%d cards=%s zones=%d keys=%d (%s) extras=%d",
		idx, name, feat[RGB_EFFECTS], feat[PER_KEY], feat[DISABLE_KEYS], feat[ONBOARD_PROFILES],
		feat[PROFILE_MANAGEMENT], #clusters, effect_cards and "yes" or "no", #ids, #key_zones, layout, #extras
	))

	if #key_zones == 0 then
		return nil
	end
	local zones = {
		{ id = "keys", name = "Keys", kind = "linear", leds = #key_zones, led_info = info },
	}
	if #extras > 0 then
		zones[2] = { id = "extras", name = "Other LEDs", kind = "linear", leds = #extras }
	end

	return {
		name = "Logitech " .. name,
		vendor = "Logitech",
		device_type = "keyboard",
		max_fps = 20,
		zones = zones,
		settings = {
			{
				key = "layout",
				name = "Key layout",
				description = "Physical layout of the keyboard; the firmware reports the keys of both.",
				type = "choice",
				default = "ansi",
				options = { { value = "ansi", name = "ANSI" }, { value = "iso", name = "ISO" } },
			},
		},
	}
end

function M.init(dev)
	local ok, e = claim(dev)
	if not ok then
		error("SetSWControl was refused (" .. tostring(e) .. ")")
	end
end

local function set_zone_color(zone_id, c)
	if zone_id == "keys" then
		for _, z in ipairs(key_zones) do
			desired[z] = c
		end
	elseif zone_id == "extras" then
		for _, z in ipairs(extras) do
			desired[z] = c
		end
	end
end

-- Off and Static are a per-key fill the keyboard keeps showing without streaming. Effects are
-- rendered by the host.
function M.apply_mode(dev, zone_id, mode)
	local c
	if mode.mode == "off" then
		c = 0
	elseif mode.mode == "static" then
		local col = mode.color or { r = 255, g = 255, b = 255 }
		c = bit32.bor(bit32.lshift(col.r or 0, 16), bit32.lshift(col.g or 0, 8), col.b or 0)
	else
		return false
	end
	set_zone_color(zone_id, c)
	paint(dev)
	return true
end

local function rgb_at(buf, i)
	local o = i * 3
	return bit32.bor(
		bit32.lshift(buffer.readu8(buf, o), 16),
		bit32.lshift(buffer.readu8(buf, o + 1), 8),
		buffer.readu8(buf, o + 2)
	)
end

function M.render(dev, frame)
	local keys = frame.keys
	if keys then
		for i, z in ipairs(key_zones) do
			desired[z] = rgb_at(keys, i - 1)
		end
	end
	local ex = frame.extras
	if ex then
		for i, z in ipairs(extras) do
			desired[z] = rgb_at(ex, i - 1)
		end
	end
	paint(dev)
end

-- Once a second: a sleeping keyboard is pinged so that a static colour (which is never
-- re-rendered) comes back as soon as it wakes up.
function M.tick(dev)
	if asleep then
		paint(dev)
	end
end

-- Shutdown: release SW control and restore onboard mode; the firmware shows its own lighting.
function M.shutdown(dev)
	if asleep then
		return -- nothing to hand back; the keyboard reclaims its lighting when it wakes
	end
	request(dev, feat[RGB_EFFECTS], FN_FX_SW_CONTROL, { 0x01, 0x00, 0x00 })
	if feat[PROFILE_MANAGEMENT] ~= 0 then
		request(dev, feat[PROFILE_MANAGEMENT], 0x60, { 0x03 })
	elseif feat[ONBOARD_PROFILES] ~= 0 then
		request(dev, feat[ONBOARD_PROFILES], 0x10, { 0x01 })
	end
end

return M
