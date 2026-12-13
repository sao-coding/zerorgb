-- zerorgb plugin for Keychron QMK/ZMK keyboards supporting the Keychron RGB VIA extension (0xA8).
-- Protocol ported from OpenRGB (QMKKeychronController, GPL-2.0-or-later) and Keychron QMK
-- firmware (2025q3, GPL-2.0-or-later). See NOTICE and README.md for provenance and scope.

local M = {}

------------------------------------------------------------------------------------------
-- Protocol constants
------------------------------------------------------------------------------------------

local PACKET_LEN = 32
local WRITE_LEN = 33 -- report id (0x00) + 32-byte raw HID payload
local REPORT_ID = 0x00
local PROBE_TIMEOUT_MS = 200
local IO_TIMEOUT_MS = 100
local READ_RETRIES = 4

local ZONE_ID = "keyboard"
local DIRECT_CHUNK = 9 -- 2 header bytes (start, count) + 9 * 3 HSV bytes = 29 payload bytes after 0xA8 0x0A
local MAX_LEDS = 255

-- VIA commands (QMKViaCommands.h)
local CMD_VIA_GET_PROTOCOL_VERSION = 0x01
local CMD_VIA_CUSTOM_SET_VALUE = 0x07
local CMD_VIA_CUSTOM_GET_VALUE = 0x08
-- NOTE: EEPROM commit commands (0x09 CUSTOM_SAVE, 0xA8 0x02 KEYCHRON_RGB_SAVE) are never sent.

local VIA_RGB_MATRIX_CHANNEL = 0x03
local VIA_RGB_MATRIX_BRIGHTNESS = 0x01
local VIA_RGB_MATRIX_EFFECT = 0x02
local VIA_RGB_MATRIX_EFFECT_SPEED = 0x03
local VIA_RGB_MATRIX_COLOR = 0x04

-- Keychron VIA extension commands (QMKKeychronController.h)
local CMD_KC_GET_PROTOCOL_VERSION = 0xA0
local CMD_KC_GET_FIRMWARE_VERSION = 0xA1
local CMD_KC_GET_SUPPORT_FEATURE = 0xA2
local CMD_KC_KEYCHRON_RGB = 0xA8

local KC_FEATURE_KEYCHRON_RGB = 0x0080

local KC_RGB_PROTOCOL_VER = 0x01
local KC_RGB_LED_COUNT = 0x05
local KC_RGB_PER_KEY_SET_TYPE = 0x08
local KC_RGB_PER_KEY_SET_COLOR = 0x0A

local EFFECT_OFF = 0
local EFFECT_SOLID = 1
local EFFECT_PER_KEY = 23
local PER_KEY_TYPE_SOLID = 0
local FALLBACK_EFFECT = 5 -- Cycle Left Right

-- Hardware effects matching OpenRGB RGBController_QMKKeychron.cpp (Keychron QMK/ZMK RGB Matrix animations).
-- Static (1) and Off (0) are handled as plain lighting modes; Direct (23) is used for render().
local HW_EFFECTS = {
	{ id = "hw:breathing", name = "Breathing", mode = 2, colors = 1, speed = true },
	{ id = "hw:band_spiral", name = "Band Spiral", mode = 3, colors = 1, speed = true },
	{ id = "hw:cycle_all", name = "Cycle All", mode = 4, colors = 0, speed = true },
	{ id = "hw:cycle_left_right", name = "Cycle Left Right", mode = 5, colors = 0, speed = true },
	{ id = "hw:cycle_up_down", name = "Cycle Up Down", mode = 6, colors = 0, speed = true },
	{ id = "hw:rainbow_moving_chevron", name = "Rainbow Moving Chevron", mode = 7, colors = 0, speed = true },
	{ id = "hw:cycle_out_in", name = "Cycle Out In", mode = 8, colors = 0, speed = true },
	{ id = "hw:cycle_out_in_dual", name = "Cycle Out In Dual", mode = 9, colors = 0, speed = true },
	{ id = "hw:cycle_pinwheel", name = "Cycle Pinwheel", mode = 10, colors = 0, speed = true },
	{ id = "hw:cycle_spiral", name = "Cycle Spiral", mode = 11, colors = 0, speed = true },
	{ id = "hw:dual_beacon", name = "Dual Beacon", mode = 12, colors = 0, speed = true },
	{ id = "hw:rainbow_beacon", name = "Rainbow Beacon", mode = 13, colors = 0, speed = true },
	{ id = "hw:jellybean_raindrops", name = "Jellybean Raindrops", mode = 14, colors = 0, speed = false },
	{ id = "hw:pixel_rain", name = "Pixel Rain", mode = 15, colors = 0, speed = false },
	{ id = "hw:typing_heatmap", name = "Typing Heatmap", mode = 16, colors = 0, speed = false },
	{ id = "hw:digital_rain", name = "Digital Rain", mode = 17, colors = 0, speed = true },
	{ id = "hw:solid_reactive_simple", name = "Solid Reactive Simple", mode = 18, colors = 1, speed = true },
	{ id = "hw:solid_reactive_multiwide", name = "Solid Reactive Multiwide", mode = 19, colors = 1, speed = true },
	{ id = "hw:solid_reactive_multinexus", name = "Solid Reactive Multinexus", mode = 20, colors = 1, speed = true },
	{ id = "hw:splash", name = "Splash", mode = 21, colors = 0, speed = true },
	{ id = "hw:solid_splash", name = "Solid Splash", mode = 22, colors = 1, speed = true },
}

local HW_BY_ID = {}
for _, e in ipairs(HW_EFFECTS) do
	HW_BY_ID[e.id] = e
end

------------------------------------------------------------------------------------------
-- State (one Luau VM per device)
------------------------------------------------------------------------------------------

local led_count = 0
local render_mode = nil -- nil | "solid" | "direct"
local solid_h, solid_s, solid_v = nil, nil, nil
local direct_bri = nil
local last_hw = nil
local initial_hw = nil
local cur_hsv = nil
local last_hsv = nil

local tx_packet = buffer.create(WRITE_LEN)

------------------------------------------------------------------------------------------
-- Helpers
------------------------------------------------------------------------------------------

local function clamp_int(v, lo, hi, default)
	if type(v) ~= "number" then
		return default
	end
	return math.max(lo, math.min(hi, math.floor(v + 0.5)))
end

local function cstring(buf, first, last)
	local out = {}
	local n = buffer.len(buf)
	for i = first, math.min(last, n - 1) do
		local b = buffer.readu8(buf, i)
		if b == 0 then
			break
		end
		out[#out + 1] = string.char(b)
	end
	return table.concat(out)
end

-- Convert 0..255 RGB into QMK's 0..255 HSV (hue mapped across 0..255).
local function rgb_to_hsv(r, g, b)
	local max_c = math.max(r, g, b)
	local min_c = math.min(r, g, b)
	local delta = max_c - min_c
	local v = max_c
	if v == 0 or delta == 0 then
		return 0, 0, v
	end

	local s = math.floor(delta * 255 / v + 0.5)
	local hue_deg
	if r == max_c then
		hue_deg = 60 * ((g - b) / delta)
		if hue_deg < 0 then
			hue_deg = hue_deg + 360
		end
	elseif g == max_c then
		hue_deg = 60 * (2 + (b - r) / delta)
	else
		hue_deg = 60 * (4 + (r - g) / delta)
	end

	local h = math.floor(hue_deg * (256 / 360) + 0.5) % 256
	return h, s, v
end

local function color_of(c)
	if c == nil then
		return 255, 255, 255
	end
	return clamp_int(c.r, 0, 255, 0), clamp_int(c.g, 0, 255, 0), clamp_int(c.b, 0, 255, 0)
end

local function write_packet(cmd, subcmd, args)
	buffer.fill(tx_packet, 0, 0)
	buffer.writeu8(tx_packet, 0, REPORT_ID)
	buffer.writeu8(tx_packet, 1, cmd)
	local offset = 2
	if subcmd ~= nil then
		buffer.writeu8(tx_packet, 2, subcmd)
		offset = 3
	end
	if args ~= nil then
		for i = 1, #args do
			buffer.writeu8(tx_packet, offset + i - 1, args[i])
		end
	end
end

-- Send a 32-byte Raw HID command (with optional subcmd and args) and drain its echoed reply.
local function send_cmd(dev, cmd, subcmd, args, timeout_ms, match_arg0)
	write_packet(cmd, subcmd, args)
	dev:write(tx_packet)
	local t = timeout_ms or IO_TIMEOUT_MS
	local min_len = match_arg0 ~= nil and 4 or (subcmd ~= nil and 3 or 2)
	for _ = 1, READ_RETRIES do
		local r = dev:read(PACKET_LEN, t)
		if r == nil then
			return nil
		end
		if buffer.len(r) >= min_len
			and buffer.readu8(r, 0) == cmd
			and (subcmd == nil or buffer.readu8(r, 1) == subcmd)
			and (match_arg0 == nil or buffer.readu8(r, 2) == match_arg0)
		then
			return r
		end
	end
	return nil
end

local function via_get_rgb_matrix(dev, value_id)
	return send_cmd(
		dev,
		CMD_VIA_CUSTOM_GET_VALUE,
		VIA_RGB_MATRIX_CHANNEL,
		{ value_id },
		PROBE_TIMEOUT_MS,
		value_id
	)
end

local function via_set_rgb_matrix(dev, value_id, b1, b2)
	local args = b2 ~= nil and { value_id, b1, b2 } or { value_id, b1 }
	send_cmd(dev, CMD_VIA_CUSTOM_SET_VALUE, VIA_RGB_MATRIX_CHANNEL, args)
end

local function reset_stream_state()
	render_mode = nil
	solid_h = nil
	solid_s = nil
	solid_v = nil
	direct_bri = nil
	last_hsv = nil
end

local function apply_hw(dev, effect, brightness, speed, h, s)
	via_set_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT, effect)
	if effect ~= EFFECT_OFF then
		if h ~= nil and s ~= nil then
			via_set_rgb_matrix(dev, VIA_RGB_MATRIX_COLOR, h, s)
		end
		if brightness ~= nil then
			via_set_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS, brightness)
		end
		if speed ~= nil then
			via_set_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT_SPEED, speed)
		end
	end
	reset_stream_state()
	last_hw = {
		effect = effect,
		brightness = brightness,
		speed = speed,
		h = h,
		s = s,
	}
end

local function enter_direct(dev, brightness)
	-- Send EFFECT before BRIGHTNESS: rgb_matrix_enable_noeeprom() clamps brightness up to 48.
	via_set_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT, EFFECT_PER_KEY)
	via_set_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS, brightness)
	send_cmd(dev, CMD_KC_KEYCHRON_RGB, KC_RGB_PER_KEY_SET_TYPE, { PER_KEY_TYPE_SOLID })
	render_mode = "direct"
	solid_h = nil
	solid_s = nil
	solid_v = nil
	direct_bri = brightness
	last_hsv = nil
end

------------------------------------------------------------------------------------------
-- Module
------------------------------------------------------------------------------------------

function M.probe(dev, _companions, _settings)
	-- Wrap all probe queries in pcall so an unsupported HID collection rejecting output writes
	-- declines cleanly instead of failing device creation.
	local ok, desc = pcall(function()
		local via_reply = send_cmd(dev, CMD_VIA_GET_PROTOCOL_VERSION, nil, nil, PROBE_TIMEOUT_MS)
		if via_reply == nil or buffer.len(via_reply) < 3 then
			return nil
		end
		local via_ver = buffer.readu8(via_reply, 1) * 256 + buffer.readu8(via_reply, 2)

		local kc_ver = 0
		local kc_reply = send_cmd(dev, CMD_KC_GET_PROTOCOL_VERSION, nil, nil, PROBE_TIMEOUT_MS)
		if kc_reply ~= nil and buffer.len(kc_reply) >= 2 then
			kc_ver = buffer.readu8(kc_reply, 1)
		end

		local fw = ""
		local fw_reply = send_cmd(dev, CMD_KC_GET_FIRMWARE_VERSION, nil, nil, PROBE_TIMEOUT_MS)
		if fw_reply ~= nil then
			fw = cstring(fw_reply, 1, PACKET_LEN - 1)
		end

		-- Feature bitmap layout (mirrors OpenRGB QMKKeychronController::CmdGetSupportFeature):
		--   QMK firmware (keychron_rgb.c): [0xA2, 0x00 (status), features_lo, features_hi] -> b0 == 0
		--   ZMK firmware:                  [0xA2, features_lo, features_hi, ...]          -> b0 ~= 0
		-- Limitation: a ZMK response with low feature byte == 0x00 is ambiguous here; kc_ver does not
		-- distinguish QMK vs ZMK cleanly, so rgb_ver > 0 below acts as a fallback gate.
		local features = 0
		local feat_reply = send_cmd(dev, CMD_KC_GET_SUPPORT_FEATURE, nil, nil, PROBE_TIMEOUT_MS)
		if feat_reply ~= nil and buffer.len(feat_reply) >= 4 then
			local b0 = buffer.readu8(feat_reply, 1)
			local b1 = buffer.readu8(feat_reply, 2)
			local b2 = buffer.readu8(feat_reply, 3)
			if b0 == 0 then
				features = b2 * 256 + b1
			else
				features = b1 * 256 + b0
			end
		end

		local rgb_ver = 0
		local rgb_ver_ok = false
		local rgb_ver_reply = send_cmd(dev, CMD_KC_KEYCHRON_RGB, KC_RGB_PROTOCOL_VER, nil, PROBE_TIMEOUT_MS)
		if rgb_ver_reply ~= nil and buffer.len(rgb_ver_reply) >= 5 and buffer.readu8(rgb_ver_reply, 2) == 0 then
			rgb_ver = buffer.readu8(rgb_ver_reply, 3) + buffer.readu8(rgb_ver_reply, 4) * 256
			rgb_ver_ok = true
		end

		if not bit32.btest(features, KC_FEATURE_KEYCHRON_RGB) and not (rgb_ver_ok and rgb_ver > 0) then
			return nil
		end

		local count_reply = send_cmd(dev, CMD_KC_KEYCHRON_RGB, KC_RGB_LED_COUNT, nil, PROBE_TIMEOUT_MS)
		if count_reply == nil or buffer.len(count_reply) < 5 or buffer.readu8(count_reply, 2) ~= 0 then
			return nil
		end
		-- 0xA8 0x05 returns a little-endian u16 count, while 0xA8 0x0A start_index is a single u8.
		local count = buffer.readu8(count_reply, 3) + buffer.readu8(count_reply, 4) * 256
		if count < 1 or count > MAX_LEDS then
			return nil
		end

		-- Read initial VIA RGB Matrix state for clean restoration on shutdown.
		local bri_r = via_get_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS)
		local eff_r = via_get_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT)
		local spd_r = via_get_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT_SPEED)
		local col_r = via_get_rgb_matrix(dev, VIA_RGB_MATRIX_COLOR)
		if eff_r ~= nil and buffer.len(eff_r) >= 4 then
			initial_hw = {
				effect = buffer.readu8(eff_r, 3),
				brightness = (bri_r ~= nil and buffer.len(bri_r) >= 4) and buffer.readu8(bri_r, 3) or 255,
				speed = (spd_r ~= nil and buffer.len(spd_r) >= 4) and buffer.readu8(spd_r, 3) or 127,
				h = (col_r ~= nil and buffer.len(col_r) >= 5) and buffer.readu8(col_r, 3) or 0,
				s = (col_r ~= nil and buffer.len(col_r) >= 5) and buffer.readu8(col_r, 4) or 255,
			}
		else
			initial_hw = nil
		end

		led_count = count
		reset_stream_state()
		last_hw = nil
		cur_hsv = buffer.create(led_count * 3)

		local effects_decl = {}
		for _, e in ipairs(HW_EFFECTS) do
			effects_decl[#effects_decl + 1] = {
				id = e.id,
				name = e.name,
				colors = e.colors,
				speed = e.speed,
			}
		end

		zrgb.log(string.format(
			"via=%d kc=%d rgb=%d features=0x%04x leds=%d fw=%q",
			via_ver, kc_ver, rgb_ver, features, led_count, fw
		))

		return {
			vendor = "Keychron",
			device_type = "keyboard",
			max_fps = 20,
			zones = {
				{
					id = ZONE_ID,
					name = "Keyboard",
					leds = led_count,
					kind = "linear",
					hardware_effects = effects_decl,
				},
			},
		}
	end)

	if not ok then
		return nil
	end
	return desc
end

function M.apply_mode(dev, zone_id, mode)
	if zone_id ~= ZONE_ID then
		return false
	end

	if mode.mode == "off" then
		apply_hw(dev, EFFECT_OFF, 0, nil, nil, nil)
		return true
	elseif mode.mode == "static" then
		local r, g, b = color_of(mode.color)
		local h, s, v = rgb_to_hsv(r, g, b)
		if v == 0 then
			apply_hw(dev, EFFECT_OFF, 0, nil, nil, nil)
		else
			apply_hw(dev, EFFECT_SOLID, v, nil, h, s)
		end
		return true
	elseif mode.mode == "effect" then
		local e = HW_BY_ID[mode.effect]
		if e == nil then
			return false -- software effect: host renders via render()
		end

		local params = mode.params or {}
		local bri_pct = clamp_int(params.brightness, 0, 100, 100)
		local spd_pct = clamp_int(params.speed, 0, 100, 50)
		local speed_byte = e.speed and math.floor(spd_pct * 255 / 100 + 0.5) or nil

		if e.colors > 0 then
			local palette = params.colors
			local r, g, b = color_of(palette and palette[1])
			local h, s, v = rgb_to_hsv(r, g, b)
			local bri = math.floor(v * bri_pct / 100 + 0.5)
			apply_hw(dev, e.mode, bri, speed_byte, h, s)
		else
			local bri = math.floor(bri_pct * 255 / 100 + 0.5)
			apply_hw(dev, e.mode, bri, speed_byte, nil, nil)
		end
		return true
	end

	return false
end

function M.render(dev, frame)
	local colors = frame[ZONE_ID]
	if colors == nil then
		return
	end

	local r0 = buffer.readu8(colors, 0)
	local g0 = buffer.readu8(colors, 1)
	local b0 = buffer.readu8(colors, 2)
	local uniform = true
	for i = 1, led_count - 1 do
		local base = i * 3
		if buffer.readu8(colors, base) ~= r0
			or buffer.readu8(colors, base + 1) ~= g0
			or buffer.readu8(colors, base + 2) ~= b0
		then
			uniform = false
			break
		end
	end

	-- Uniform frames (e.g. breathing, color_cycle) use VIA Solid Color because Keychron's
	-- per_key_rgb_solid ignores per-LED V (overwriting hsv.v with rgb_matrix_config.hsv.v),
	-- which prevents dimming and turns v=0 (where S=0) white. Sending EFFECT before BRIGHTNESS
	-- avoids rgb_matrix_enable_noeeprom()'s turn-off threshold clamp (48) and dims smoothly 0..255.
	if uniform then
		local h, s, v = rgb_to_hsv(r0, g0, b0)
		if render_mode ~= "solid" then
			via_set_rgb_matrix(dev, VIA_RGB_MATRIX_EFFECT, EFFECT_SOLID)
			if v > 0 then
				via_set_rgb_matrix(dev, VIA_RGB_MATRIX_COLOR, h, s)
				solid_h, solid_s = h, s
			else
				solid_h, solid_s = nil, nil
			end
			via_set_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS, v)
			solid_v = v
			render_mode = "solid"
			direct_bri = nil
			last_hsv = nil
		else
			if v > 0 and (h ~= solid_h or s ~= solid_s) then
				via_set_rgb_matrix(dev, VIA_RGB_MATRIX_COLOR, h, s)
				solid_h, solid_s = h, s
			end
			if v ~= solid_v then
				via_set_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS, v)
				solid_v = v
			end
		end
		return
	end

	local expected_bytes = led_count * 3
	if cur_hsv == nil or buffer.len(cur_hsv) ~= expected_bytes then
		cur_hsv = buffer.create(expected_bytes)
		last_hsv = nil
	end

	local max_v = 0
	for i = 0, led_count - 1 do
		local base = i * 3
		local r = buffer.readu8(colors, base)
		local g = buffer.readu8(colors, base + 1)
		local b = buffer.readu8(colors, base + 2)
		local h, s, v = rgb_to_hsv(r, g, b)
		if v > max_v then
			max_v = v
		end
		buffer.writeu8(cur_hsv, base, h)
		buffer.writeu8(cur_hsv, base + 1, s)
		buffer.writeu8(cur_hsv, base + 2, v)
	end

	-- Keychron's stock per_key_rgb_solid (per_key_rgb.c) replaces each LED's V with global
	-- rgb_matrix_config.hsv.v, so on stock firmware keys with v=0 in mixed frames still inherit
	-- global brightness (black keys light up white when max_v > 0, matching OpenRGB's output).
	-- Tracking max_v in global brightness still dims globally dimmed non-uniform effects, and
	-- scaling non-zero per-LED V against max_v avoids resending unchanged 0xA8 0x0A chunks when
	-- global brightness scales proportionally (and avoids double-dimming if firmware scales V).
	if max_v > 0 and max_v < 255 then
		for i = 0, led_count - 1 do
			local v_pos = i * 3 + 2
			local v = buffer.readu8(cur_hsv, v_pos)
			if v > 0 then
				buffer.writeu8(cur_hsv, v_pos, math.floor(v * 255 / max_v + 0.5))
			end
		end
	end

	if render_mode ~= "direct" then
		enter_direct(dev, max_v)
	elseif max_v ~= direct_bri then
		via_set_rgb_matrix(dev, VIA_RGB_MATRIX_BRIGHTNESS, max_v)
		direct_bri = max_v
	end

	local args = {}
	for start = 0, led_count - 1, DIRECT_CHUNK do
		local count = math.min(DIRECT_CHUNK, led_count - start)
		local first_byte = start * 3
		local last_byte = (start + count) * 3 - 1
		local changed = last_hsv == nil
		if not changed then
			for pos = first_byte, last_byte do
				if buffer.readu8(cur_hsv, pos) ~= buffer.readu8(last_hsv, pos) then
					changed = true
					break
				end
			end
		end

		if changed then
			table.clear(args)
			args[1] = start
			args[2] = count
			for i = 0, count - 1 do
				local src = (start + i) * 3
				local dst = 3 + i * 3
				args[dst] = buffer.readu8(cur_hsv, src)
				args[dst + 1] = buffer.readu8(cur_hsv, src + 1)
				args[dst + 2] = buffer.readu8(cur_hsv, src + 2)
			end
			send_cmd(dev, CMD_KC_KEYCHRON_RGB, KC_RGB_PER_KEY_SET_COLOR, args)
		end
	end

	if last_hsv == nil then
		last_hsv = buffer.create(expected_bytes)
	end
	buffer.copy(last_hsv, 0, cur_hsv, 0, expected_bytes)
end

function M.shutdown(dev)
	if render_mode == nil then
		return
	end

	local target = last_hw
	if target == nil then
		if initial_hw ~= nil and initial_hw.effect ~= EFFECT_PER_KEY then
			target = initial_hw
		else
			target = {
				effect = FALLBACK_EFFECT,
				brightness = 255,
				speed = 127,
				h = 0,
				s = 255,
			}
		end
	end

	apply_hw(dev, target.effect, target.brightness, target.speed, target.h, target.s)
end

return M
