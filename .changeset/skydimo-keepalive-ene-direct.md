---
default: patch
---

Fix two lighting devices. A Skydimo strip with a static colour no longer turns off after a moment: the colour is now sent again every half second while nothing else changes. ENE Aura RAM (for example TeamGroup T-Force DDR5) can be controlled again after the app was closed or killed while a software effect was running: the sticks stay in a "direct" state that ignored static colours and hardware effects, and the driver now reads that state when it starts.
