# Golden tests

Run: `PLUGIN_RUN=/path/to/plugin_run tools/run_all.sh check` (or `update` to regenerate);
`tools/check-plugins.sh` at the repository root builds `plugin_run` and does it for every plugin.

The fixtures are hand-written from `docs/protocol.md`, not captured from a hub, so these tests pin
the bytes we send and do not prove that a real hub accepts them.
