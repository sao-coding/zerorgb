---
default: patch
---

Move the Lian Li 8.8" screen H.264 flow-control values (chunk size, buffer thresholds) from core into its plugin; core now only waits for a generic ready signal.
