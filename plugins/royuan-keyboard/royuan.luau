-- Pure protocol code of the Royuan keyboard profiles (legacy + PK02 per-key; no device access, unit-testable).
-- Ported from OpenRGB (GPL-2.0-or-later) at commit 8e12f5b645977b1445a01595d0fe9942b04d8e0e:
--   Controllers/RoyuanKeyboardController/RoyuanKeyboardController.cpp (EpomakerLegacy profile,
--   SendUpdate, CalculateChecksum) and EpomakerController/*. See NOTICE.

local R = {}

R.REPORT_ID = 0x00
R.PACKET_LEN = 65 -- report id + 64 data bytes
R.CMD_SET_LED_PARAMS = 0x07
-- PK02 (per-key profile) commands, see docs/hardware/royuan-keyboard.md. Never sent: 0x7F, 0x30, 0x31.
R.CMD_SET_USERPIC = 0x0C
R.CMD_SET_DIRECT = 0x0E
R.CMD_GET_LEDPARAM = 0x87
R.MODE_USERPIC = 13
R.MODE_SCREEN_COLOR = 21
R.PIC_BYTES = 392 -- 7 frames x 56 bytes; 128 slots x 3 bytes = 384 are used, the rest is zero

R.DAZZLE_SINGLE = 0x07
R.DAZZLE_RANDOM = 0x08
R.BRIGHTNESS_MAX = 4
R.BRIGHTNESS_DEFAULT = 4
R.SPEED_DEFAULT = 4

-- Checksum algorithm: `legacy` here, per model in layouts/<name>.meta.toml (`checksum`). "npot" = OpenRGB's NextPowerOfTwo: sum of the
-- covered bytes, p = smallest power of two >= sum (starting at 1), checksum = (p - sum - 1) & 0xFF.
-- "ones" = ones complement, 0xFF - (sum & 0xFF) (what the vendor software computes by hand). The
-- two only agree when 128 < sum <= 255 (and for some larger sums), so a single capture cannot tell
-- them apart. PK02 (yc500) verified on hardware: only "ones" is accepted. The generic legacy profile
-- (OpenRGB, TH80 Pro class) keeps "npot" until another board proves otherwise.
R.CHECKSUM_PROFILES = {
	legacy = "npot", -- POJUN / Epomaker TH80 Pro class (OpenRGB)
}

-- Sum of bytes[first..last] -> checksum byte. `algo` defaults to the legacy profile's.
function R.checksum(bytes, first, last, algo)
	algo = algo or R.CHECKSUM_PROFILES.legacy
	local sum = 0
	for i = first, last do
		sum = sum + bytes[i]
	end
	if algo == "ones" then
		return 255 - bit32.band(sum, 0xFF)
	end
	local p = 1
	while p < sum do
		p = p * 2
	end
	return bit32.band(p - sum - 1, 0xFF)
end

-- Build the 65 byte SET_LED_PARAMS feature report. Index 1 of the Lua array = report id
-- (buffer offset 0); the OpenRGB "byte N after the report id" is array index N + 1.
-- state = { mode, speed, brightness, option, dazzle, r, g, b }
function R.build_packet(state, algo)
	local b = table.create(R.PACKET_LEN, 0)
	b[1] = R.REPORT_ID
	b[2] = R.CMD_SET_LED_PARAMS
	b[3] = state.mode
	b[4] = state.speed
	b[5] = state.brightness
	b[6] = bit32.bor(state.option, state.dazzle)
	b[7] = state.r
	b[8] = state.g
	b[9] = state.b
	b[10] = R.checksum(b, 2, 9, algo) -- "BIT8": byte 8 over bytes 0..7
	return b
end

-- Hardware modes, copied from RGBController_EpomakerController.cpp / EpomakerController.h.
--   id        effect id suffix ("hw:" .. id)
--   mode      value of byte 2
--   speed     maximum speed value, nil = the mode has no speed (OpenRGB sends 0)
--   colors    1 = single colour supported, 0 = the colour byte is ignored
--   random    true = the mode supports the random/rainbow ("dazzle") colouring
--   options   list of { id suffix, option byte, name key }; first entry is the default (0x00)
-- "Off" (0x00) and "Always on" (0x01) are driven by the host's off / static modes. Light shadow
-- (0x15) is in EpomakerController.h but OpenRGB never registers it as a mode, so it is not offered.
R.MODES = {
	{ id = "breathing", mode = 0x02, speed = 5, colors = 1, random = false },
	{ id = "spectrum_cycle", mode = 0x03, speed = 4, colors = 0, random = false },
	{
		id = "drift", mode = 0x04, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "right" }, { "_left", 0x10, "left" }, { "_down", 0x20, "down" }, { "_up", 0x30, "up" } },
	},
	{ id = "waves_ripple", mode = 0x05, speed = nil, colors = 1, random = true },
	{ id = "stars_twinkle", mode = 0x06, speed = 5, colors = 1, random = true },
	{
		id = "steady_stream", mode = 0x07, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "zigzag" }, { "_return", 0x10, "return" } },
	},
	{ id = "reactive", mode = 0x08, speed = 5, colors = 1, random = true },
	{ id = "peaks_rising", mode = 0x09, speed = 5, colors = 1, random = true },
	{ id = "sine_wave", mode = 0x0A, speed = 5, colors = 1, random = true },
	{
		id = "caispring_surging", mode = 0x0B, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "out" }, { "_in", 0x10, "in" } },
	},
	{
		id = "flowers_blooming", mode = 0x0C, speed = 5, colors = 1, random = true,
		options = { { "", 0x00, "right" }, { "_left", 0x10, "left" } },
	},
	{ id = "laser", mode = 0x0E, speed = 5, colors = 1, random = true },
	{
		id = "peak_turn", mode = 0x0F, speed = 4, colors = 1, random = true,
		options = { { "", 0x00, "anticlockwise" }, { "_clockwise", 0x10, "clockwise" } },
	},
	{ id = "inclined_rain", mode = 0x10, speed = 5, colors = 1, random = true },
	{ id = "snow", mode = 0x11, speed = 4, colors = 1, random = true },
	{ id = "meteor", mode = 0x12, speed = 4, colors = 1, random = true },
	{ id = "through_the_snow", mode = 0x13, speed = 4, colors = 1, random = true },
}

-- Flattened effect list: one entry per (mode, option) with the full effect id.
function R.effects()
	local list = {}
	for _, m in ipairs(R.MODES) do
		if m.options then
			for _, o in ipairs(m.options) do
				list[#list + 1] = { id = "hw:" .. m.id .. o[1], base = m.id, spec = m, option = o[2], option_key = o[3], variant = o[1] ~= "" }
			end
		else
			list[#list + 1] = { id = "hw:" .. m.id, base = m.id, spec = m, option = 0x00, option_key = nil, variant = false }
		end
	end
	return list
end

local function clamp(v, lo, hi)
	if v < lo then
		return lo
	elseif v > hi then
		return hi
	end
	return v
end

-- Host 0..100 -> device 0..max (rounded).
function R.scale(percent, max)
	if type(percent) ~= "number" then
		return nil
	end
	return clamp(math.floor(clamp(percent, 0, 100) * max / 100 + 0.5), 0, max)
end

local function byte(v)
	if type(v) ~= "number" then
		return 0
	end
	return clamp(math.floor(v), 0, 255)
end

-- Translate a host mode (apply_mode argument) into a packet state, or nil when the mode is not a
-- hardware mode of this keyboard (software effects, direct).
-- random_colors: device setting; applies to modes that support the random colouring.
function R.state_for(mode, effects_by_id, random_colors)
	if mode.mode == "off" then
		return { mode = 0x00, speed = 0, brightness = 0, option = 0, dazzle = R.DAZZLE_SINGLE, r = 0, g = 0, b = 0 }
	elseif mode.mode == "static" then
		local c = mode.color or {}
		return {
			mode = 0x01, speed = 0, brightness = R.BRIGHTNESS_MAX, option = 0, dazzle = R.DAZZLE_SINGLE,
			r = byte(c.r), g = byte(c.g), b = byte(c.b),
		}
	elseif mode.mode == "effect" then
		local e = effects_by_id[mode.effect]
		if e == nil then
			return nil
		end
		local p = mode.params or {}
		local spec = e.spec
		local r, g, b = 0, 0, 0
		if spec.colors > 0 then
			-- No palette given ("effect default"): white, black would look like "off".
			local c = p.colors and p.colors[1]
			if c ~= nil then
				r, g, b = byte(c.r), byte(c.g), byte(c.b)
			else
				r, g, b = 255, 255, 255
			end
		end
		local speed = 0
		if spec.speed ~= nil then
			speed = R.scale(p.speed, spec.speed) or math.min(R.SPEED_DEFAULT, spec.speed)
		end
		local brightness = R.scale(p.brightness, R.BRIGHTNESS_MAX) or R.BRIGHTNESS_DEFAULT
		local dazzle = R.DAZZLE_SINGLE
		if spec.random and random_colors then
			dazzle = R.DAZZLE_RANDOM
		end
		return { mode = spec.mode, speed = speed, brightness = brightness, option = e.option, dazzle = dazzle, r = r, g = g, b = b }
	end
	return nil
end

function R.same_state(a, b)
	return a ~= nil and b ~= nil and a.mode == b.mode and a.speed == b.speed and a.brightness == b.brightness
		and a.option == b.option and a.dazzle == b.dazzle and a.r == b.r and a.g == b.g and a.b == b.b
end

-- ---------------------------------------------------------------------------------------------
-- PK02 / per-key profile (vendor protocol observed from the vendor app; unverified on hardware)
-- ---------------------------------------------------------------------------------------------

-- "BIT7": byte 7 over bytes 0..6. `b` is a 65 entry array (index 1 = report id).
local function seal7(b, algo)
	b[9] = R.checksum(b, 2, 8, algo)
	return b
end

-- Raw SET_LEDPARAM (BIT8). p = { mode, speed, brightness, option, r, g, b }, all raw bytes.
function R.ledparam_packet(p, algo)
	return R.build_packet({
		mode = p.mode, speed = p.speed, brightness = p.brightness, option = p.option, dazzle = 0,
		r = p.r, g = p.g, b = p.b,
	}, algo)
end

-- Mode 13 "user picture", picture 1 (option 0x00); the vendor writes colour 0,200,200 with it.
function R.userpic_select_packet(algo)
	return R.ledparam_packet({ mode = R.MODE_USERPIC, speed = 4, brightness = 4, option = 0x00, r = 0, g = 200, b = 200 }, algo)
end

-- Mode 21 "screen colour": the mode in which 0x0E colours show.
function R.screen_select_packet(algo)
	return R.ledparam_packet({ mode = R.MODE_SCREEN_COLOR, speed = 4, brightness = 4, option = 0x07, r = 0, g = 0, b = 0 }, algo)
end

-- GET_LEDPARAM: only answers with the BIT7 checksum (verified on a PK02).
function R.get_ledparam_packet(algo)
	local p = table.create(R.PACKET_LEN, 0)
	p[2] = R.CMD_GET_LEDPARAM
	return seal7(p, algo)
end

-- Reply buffer (byte 0 = report id) -> raw LEDPARAM fields, or nil when it is not a 0x87 reply.
function R.parse_ledparam(reply)
	if reply == nil or buffer.len(reply) < 9 or buffer.readu8(reply, 1) ~= R.CMD_GET_LEDPARAM then
		return nil
	end
	return {
		mode = buffer.readu8(reply, 2), speed = buffer.readu8(reply, 3), brightness = buffer.readu8(reply, 4),
		option = buffer.readu8(reply, 5), r = buffer.readu8(reply, 6), g = buffer.readu8(reply, 7), b = buffer.readu8(reply, 8),
	}
end

-- GET_USERPIC for read page 0..5: [0x8C, layer 0, page], BIT7 (verified: only answers with it).
-- The reply is the raw page: 64 picture bytes (6 pages = 384 bytes = 128 slots x 3).
R.CMD_GET_USERPIC = 0x8C
R.PIC_PAGES = 6
function R.get_userpic_packet(page, algo)
	local p = table.create(R.PACKET_LEN, 0)
	p[2] = R.CMD_GET_USERPIC
	p[3] = 0
	p[4] = page
	return seal7(p, algo)
end

-- SET_USERPIC_SIMPLE 0x14: one key of the stored picture. [0x14, layer 0, slot, ..., checksum at 7,
-- r g b at 8..10], BIT7. Verified on a PK02 over the receiver: it changes exactly that slot's 3
-- bytes in the stored picture, shows at once in mode 13, survives a power cycle, and is never
-- acknowledged.
R.CMD_SET_USERPIC_SIMPLE = 0x14
function R.userpic_simple_packet(slot, r, g, b, algo)
	local p = table.create(R.PACKET_LEN, 0)
	p[2] = R.CMD_SET_USERPIC_SIMPLE
	p[3] = 0
	p[4] = slot
	seal7(p, algo)
	p[10], p[11], p[12] = r, g, b
	return p
end

-- Slots (0..127) whose 3 picture bytes differ between a and b (1-based byte arrays).
function R.picture_diff_slots(a, b)
	local slots = {}
	for s = 0, 127 do
		local o = s * 3
		if (a[o + 1] or 0) ~= (b[o + 1] or 0) or (a[o + 2] or 0) ~= (b[o + 2] or 0) or (a[o + 3] or 0) ~= (b[o + 3] or 0) then
			slots[#slots + 1] = s
		end
	end
	return slots
end

-- SET_DIRECT 0x0E: R, G, B at bytes 1..3, BIT7 checksum.
function R.direct_packet(r, g, b, algo)
	local p = table.create(R.PACKET_LEN, 0)
	p[2] = R.CMD_SET_DIRECT
	p[3], p[4], p[5] = r, g, b
	return seal7(p, algo)
end

-- The 7 SET_USERPIC frames for `data` (1-based array, up to R.PIC_BYTES bytes, 3 per slot).
-- Frame: [0]=0x0C [1]=layer 0 [2..3]=u16 LE 384 [4]=frame [5..6]=0 [7]=cksum [8..63]=56 data bytes.
function R.userpic_frames(data, algo)
	local frames = {}
	for f = 0, 6 do
		local p = table.create(R.PACKET_LEN, 0)
		p[2] = R.CMD_SET_USERPIC
		p[3] = 0
		p[4] = 0x80
		p[5] = 0x01
		p[6] = f
		seal7(p, algo)
		for i = 1, 56 do
			p[9 + i] = data[f * 56 + i] or 0
		end
		frames[#frames + 1] = p
	end
	return frames
end

function R.layout_by_name(layouts, name)
	for _, l in ipairs(layouts) do
		if l.name == name then
			return l
		end
	end
	return nil
end

-- The LEDs of a layout that have a drawn key (x ~= nil), in slot order: host LED i = list[i].
function R.layout_leds(layout)
	local list = {}
	for _, row in ipairs(layout.leds) do
		if row[4] ~= nil then
			list[#list + 1] = { slot = row[1], key = row[2], hid = row[3], x = row[4], y = row[5], w = row[6], h = row[7] }
		end
	end
	return list
end

-- 1-based index of the LED whose rectangle centre is closest to the centre of all rectangles'
-- bounding box.
function R.central_led(leds)
	if #leds == 0 then
		return 1
	end
	local x0, y0, x1, y1 = math.huge, math.huge, -math.huge, -math.huge
	for _, l in ipairs(leds) do
		x0, y0 = math.min(x0, l.x), math.min(y0, l.y)
		x1, y1 = math.max(x1, l.x + l.w), math.max(y1, l.y + l.h)
	end
	local cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
	local best, best_d = 1, math.huge
	for i, l in ipairs(leds) do
		local dx, dy = l.x + l.w / 2 - cx, l.y + l.h / 2 - cy
		local d = dx * dx + dy * dy
		if d < best_d then
			best, best_d = i, d
		end
	end
	return best
end

-- Zone frame (RGB bytes, 3 per LED, a buffer) -> picture data (1-based array of R.PIC_BYTES).
function R.picture_from_frame(leds, frame)
	local pic = table.create(R.PIC_BYTES, 0)
	for i, led in ipairs(leds) do
		local o, d = (i - 1) * 3, led.slot * 3
		pic[d + 1] = buffer.readu8(frame, o)
		pic[d + 2] = buffer.readu8(frame, o + 1)
		pic[d + 3] = buffer.readu8(frame, o + 2)
	end
	return pic
end

function R.same_picture(a, b)
	if a == nil or b == nil then
		return false
	end
	for i = 1, R.PIC_BYTES do
		if a[i] ~= b[i] then
			return false
		end
	end
	return true
end

-- Average colour of a zone frame of n LEDs: r, g, b (0..255).
function R.average(frame, n)
	if n == 0 then
		return 0, 0, 0
	end
	local r, g, b = 0, 0, 0
	for i = 0, n - 1 do
		r = r + buffer.readu8(frame, i * 3)
		g = g + buffer.readu8(frame, i * 3 + 1)
		b = b + buffer.readu8(frame, i * 3 + 2)
	end
	return math.floor(r / n + 0.5), math.floor(g / n + 0.5), math.floor(b / n + 0.5)
end

-- ---------------------------------------------------------------------------------------------
-- 2.4 GHz receiver (3151:4011) relay. Protocol facts from the sharkfin PROTOCOL.md (hardware-
-- verified there, not yet by us), see docs/hardware/royuan-keyboard.md. The receiver only passes
-- a packet to the keyboard after a "select relay target" packet; without it the packet is dropped.
-- ---------------------------------------------------------------------------------------------

R.DONGLE_PIDS = { [0x4011] = true }
R.CMD_RF_TARGET = 0xF6 -- [0xF6, 10]: relay the next packet to the keyboard
R.CMD_RF_STATUS = 0xF7
R.CMD_RF_LINK = 0xFB
R.CMD_RF_RELEASE = 0xFC -- bare: release a relayed reply for reading
-- Never sent: 0xF8 (RF bootloader), reset. 0xF0 / 0xF1 are unsupported on 0x4011.
R.RF_TARGET_KEYBOARD = 10
R.RF_POLLS = 5 -- status polls per wait
R.RF_POLL_MS = 100 -- between two polls
R.RF_GAP_MS = 70 -- the receiver accepts the next packet this long after a relayed SET
R.RF_ACK_POLLS = 3 -- status polls after a SET looking for its acknowledgement (status byte 0)
R.RF_ACK_POLL_MS = 20
-- The status byte 3 ("keyboard online") is documented as 0 = online but not verified by us, so
-- by default only "the receiver accepts a command to relay" (byte 5) decides offline.
R.RF_TRUST_ONLINE_FLAG = false
-- Realtime colour over RF: one relayed SET costs about R.RF_GAP_MS * 2 + polls, so cap the rate.
R.RF_REALTIME_FPS = 5

-- Receiver opcode packet: opcode (+ one argument), BIT7 ones-complement checksum.
function R.rf_packet(cmd, arg)
	local p = table.create(R.PACKET_LEN, 0)
	p[2] = cmd
	if arg ~= nil then
		p[3] = arg
	end
	return seal7(p, "ones")
end

-- 0xF7 reply buffer -> { waiting, battery, online, ready, targets } or nil.
-- Reply bytes (without the report id): 0 = relayed reply waiting, 1 = battery %, 3 = keyboard
-- online flag, 5 = receiver accepts a command to relay, 6 = 1 keyboard / 2 mouse / 3 both.
function R.parse_rf_status(reply)
	if reply == nil or buffer.len(reply) < 8 then
		return nil
	end
	local st = {
		waiting = buffer.readu8(reply, 1) == 1,
		battery = buffer.readu8(reply, 2),
		flag = buffer.readu8(reply, 4),
		ready = buffer.readu8(reply, 6) == 1,
		targets = buffer.readu8(reply, 7),
	}
	st.online = st.flag == 0
	return st
end

-- Poll 0xF7 until `field` ("ready" / "waiting") is true: up to R.RF_POLLS polls, R.RF_POLL_MS apart.
local function rf_wait(dev, sleep, field)
	for i = 1, R.RF_POLLS do
		dev:send_feature(R.rf_packet(R.CMD_RF_STATUS))
		local st = R.parse_rf_status(dev:get_feature(0, R.PACKET_LEN))
		if st ~= nil then
			if R.RF_TRUST_ONLINE_FLAG and not st.online then
				return nil, "offline"
			end
			if st[field] then
				return st
			end
		end
		if i < R.RF_POLLS then
			sleep(R.RF_POLL_MS)
		end
	end
	return nil, "offline"
end

-- Read the reply the receiver holds for us: bare 0xFC releases it, then one feature read.
local function rf_release(dev)
	dev:send_feature(R.rf_packet(R.CMD_RF_RELEASE))
	return dev:get_feature(0, R.PACKET_LEN)
end

-- Steps 1 and 2 of an exchange: wait until the receiver accepts a command, select the keyboard.
-- The receiver also keeps an answer for a SET (observed on hardware: status byte 0 stays 1 until
-- the reply is released), and a later GET would read that stale reply, so any waiting reply is
-- drained first.
local function rf_begin(dev, sleep)
	local ready = nil
	local polls, drains = 0, 0
	while polls < R.RF_POLLS do
		dev:send_feature(R.rf_packet(R.CMD_RF_STATUS))
		local st = R.parse_rf_status(dev:get_feature(0, R.PACKET_LEN))
		if st ~= nil and st.waiting and drains < 4 then
			drains = drains + 1
			rf_release(dev)
		elseif st ~= nil and st.ready then
			ready = st
			break
		else
			polls = polls + 1
			if polls < R.RF_POLLS then
				sleep(R.RF_POLL_MS)
			end
		end
	end
	if ready == nil then
		return nil, "offline"
	end
	dev:send_feature(R.rf_packet(R.CMD_RF_TARGET, R.RF_TARGET_KEYBOARD))
	sleep(R.RF_GAP_MS)
	return ready
end

-- One status poll: true = the receiver accepts a command to relay (keyboard reachable), false =
-- not, nil = unreadable reply. Sends nothing to the keyboard.
function R.relay_ready(dev)
	dev:send_feature(R.rf_packet(R.CMD_RF_STATUS))
	local st = R.parse_rf_status(dev:get_feature(0, R.PACKET_LEN))
	if st == nil then
		return nil
	end
	return st.ready
end

-- Relayed SET. Returns true when the packet was sent, false (+ reason) when the keyboard is
-- unreachable (nothing was written). After the packet the receiver holds an acknowledgement that
-- must be drained (poll 0xF7 byte 0, 0xFC, read); the second return value is that reply buffer
-- (byte 0 = report id, byte 1 = the echoed opcode) or nil when none showed up within `polls`
-- status polls (default R.RF_ACK_POLLS).
function R.relay_set(dev, sleep, packet, polls)
	polls = polls or R.RF_ACK_POLLS
	local st, why = rf_begin(dev, sleep)
	if st == nil then
		return false, why
	end
	dev:send_feature(packet)
	sleep(R.RF_GAP_MS)
	for i = 1, polls do
		dev:send_feature(R.rf_packet(R.CMD_RF_STATUS))
		local s = R.parse_rf_status(dev:get_feature(0, R.PACKET_LEN))
		if s ~= nil and s.waiting then
			return true, rf_release(dev)
		end
		if i < polls then
			sleep(R.RF_ACK_POLL_MS)
		end
	end
	return true, nil
end

-- Does `reply` (a drained acknowledgement) acknowledge SET_USERPIC frame `frame` (0..6)? It must
-- echo opcode 0x0C. The request header is [0x0C, layer, len lo, len hi, frame]: when the reply
-- carries a frame number that is not this one it is the ack of an earlier frame (stale). A reply
-- without any frame number (all zero there) is accepted for frame 0 and 1 by opcode alone; the
-- picture readback is the authority, this only decides about re-sending a frame early.
function R.userpic_ack_ok(reply, frame)
	if reply == nil or buffer.len(reply) < 6 or buffer.readu8(reply, 1) ~= R.CMD_SET_USERPIC then
		return false
	end
	local n = buffer.readu8(reply, 5)
	return n == frame or n == 0
end

-- Relayed GET. Returns the keyboard's reply buffer, or nil + "offline" (receiver not ready) /
-- "no_reply" (the keyboard did not answer in time).
function R.relay_get(dev, sleep, packet)
	local st, why = rf_begin(dev, sleep)
	if st == nil then
		return nil, why
	end
	dev:send_feature(packet)
	sleep(R.RF_GAP_MS)
	if rf_wait(dev, sleep, "waiting") == nil then
		return nil, "no_reply"
	end
	return rf_release(dev)
end

return R
