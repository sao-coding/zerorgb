# zerorgb for Home Assistant

Control the lighting, fans and screens that [zerorgb](https://github.com/sao-coding/zerorgb) manages on your PC from
Home Assistant. It only uses zerorgb's documented [local HTTP + WebSocket API](https://github.com/sao-coding/zerorgb/blob/main/docs/api.md):
state is **pushed** over the event socket (`local_push`), so changes made in zerorgb, by a profile
or by another client show up immediately.

## Requirements

- zerorgb with **Settings → Local API** turned on.
- If Home Assistant runs on another machine than zerorgb: also turn on **Allow LAN access**.
  There is no TLS, so only do this on a trusted network. While it is on, zerorgb advertises
  `_zerorgb._tcp` (mDNS) so Home Assistant can offer it under *Discovered*.
- The API **token** (Settings → Local API → copy). Regenerating it in zerorgb makes Home Assistant
  ask for the new one (re-authentication).
- Home Assistant **2026.11** or newer.

## Install

**HACS (custom repository).** HACS → ⋮ → *Custom repositories* → repository
`https://github.com/sao-coding/zerorgb-ha`, category *Integration* → install **zerorgb** →
restart Home Assistant.

**Manual.** Copy `custom_components/zerorgb` into your Home Assistant config directory
(`<config>/custom_components/zerorgb`) and restart.

Then *Settings → Devices & services → Add integration → zerorgb*. Enter host, port (default
`6743`) and the token. The setup checks `GET /v1/info` and an authenticated `GET /v1/devices`.

## Setup

*Settings → Devices & services*: if zerorgb has *Allow LAN access* on, it appears under
*Discovered* (zeroconf) — click *Add* and paste the token. Otherwise *Add integration → zerorgb*
and enter host, port and token.

## Entities

One Home Assistant device per zerorgb device (linked to the zerorgb PC through `via_device`) plus
the PC itself.

| Platform | Entity | Notes |
|---|---|---|
| light | one per lighting device; one per zone when a device has several zones; **All lights** (PC) | on/off, brightness, RGB, effects (software effects, plus a zone's hardware effects). Brightness is baked into static colors, as zerorgb has no separate level. |
| fan | one per fan/pump channel | percentage = fixed duty; presets `curve` and `hardware`. `curve` reuses the last curve seen, else a default CPU-temperature curve. Pumps cannot be turned off. |
| sensor | fan RPM per channel with a tachometer; temperature sensors from `GET /v1/sensors` | HWiNFO readings are disabled by default. Sensors refresh every 30 s; RPM is pushed (about 1 Hz, see *Options*). |
| select | display mode (off / color / media), display rotation (0/90/180/270); **Profile** (PC) | gauge/panel modes are set in zerorgb and show as unknown here. Mode *color* reuses the last color (else white); *media* needs a media path first. |
| number | display brightness | only for screens whose brightness can be set |
| text | display media path | absolute local path on the zerorgb PC (png/jpg/gif) |
| button | Rescan devices (PC) | |

Devices appearing or disappearing in zerorgb add or remove their entities at runtime. Everything
becomes *unavailable* when the event socket drops; it reconnects with exponential backoff
(1 s up to 60 s) and re-reads the full device list.

## Options

*Live fan telemetry* (default on) controls `?telemetry=` on the event socket. Turn it off if you do
not need second-by-second RPM.

## Troubleshooting

- **Not discovered:** mDNS only works on the same network segment, and only while *Allow LAN
  access* is on. Add it manually with host and port instead.
- **Cannot connect:** check that *Local API* is on in zerorgb, the port matches (default `6743`),
  and the firewall on the zerorgb PC allows it. There is no TLS.
- **Invalid token / re-authentication prompt:** the token was regenerated in zerorgb; copy the new
  one from *Settings → Local API*.
- **Everything unavailable:** the event socket dropped (zerorgb closed or PC asleep). It
  reconnects automatically with backoff.
- **Debug logs:** add `custom_components.zerorgb: debug` under `logger:` in
  `configuration.yaml`, then attach the log when [opening an issue](https://github.com/sao-coding/zerorgb-ha/issues).

## Development

This folder is developed in the [zerorgb monorepo](https://github.com/sao-coding/zerorgb)
(`integrations/home-assistant/`) and mirrored here by a GitHub Action; please open issues here
and pull requests against the monorepo.

## Tests

```sh
python -m venv .venv && . .venv/bin/activate   # Python 3.13 for current Home Assistant
pip install -r requirements_test.txt
pytest
```
