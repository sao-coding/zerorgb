---
default: patch
---

Fix SMBus errors when setting a static color or turning off Corsair Vengeance RGB DDR5 lighting by waiting for the controller to finish processing each configuration before sending the next one.
