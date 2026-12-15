---
default: minor
---

Read the CPU temperature and motherboard fan speeds through PawnIO, and remove the HWiNFO sensor reader. `system:cpu.temp` now comes from the CPU itself (AMD Zen and Intel), and `mobo:fan<N>.rpm` reads fans on Nuvoton NCT6779D–NCT6799D Super-IO chips (read-only; the BIOS keeps controlling them). Both need PawnIO and Administrator. The fan curve mode is hidden in the UI for now.
