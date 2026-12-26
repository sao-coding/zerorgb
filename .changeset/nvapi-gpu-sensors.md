---
default: patch
---

Read NVIDIA GPU temp, load, and fan sensors through NvAPI on Windows instead of loading NVML at startup, and load NVML on demand only while an active display or binding consumes `gpu*:power` (unloading after 30 s idle).
