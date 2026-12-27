---
default: minor
---

Add the headless `zerorgb daemon` subcommand (`zerorgb-cli`), feature-gate desktop capture and media dependencies in `zerorgb-runtime`, add Windows named pipe DACL support so unelevated interactive users can connect to an elevated daemon, add `DELETE /v1/assets/{id}` to the HTTP API, and ship `zerorgb-headless` Linux `.deb` and `.rpm` packages with a `systemd` unit.
