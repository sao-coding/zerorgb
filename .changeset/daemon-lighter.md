---
default: patch
---

The background service uses about 10 MB less memory: it no longer keeps a hidden console host alive, runs fewer idle threads, and returns freed memory to Windows sooner.
