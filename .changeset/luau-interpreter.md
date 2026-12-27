---
default: patch
---

Use about 4 MB less memory per installed plugin: plugin scripts now run on the Luau interpreter instead of the JIT, which reserved a code buffer for every plugin. CPU use stays the same.
