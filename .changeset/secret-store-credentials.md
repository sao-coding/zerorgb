---
default: minor
---

Store the HTTP API token and the MQTT password in the system keyring (Windows Credential Manager, Secret Service on Linux) instead of `config.json`, with a file only your user can read as the fallback. After updating, the HTTP API gets a new token, so update it in your integrations, and enter the MQTT password again.
