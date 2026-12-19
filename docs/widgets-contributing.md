# Contributing Widgets and Designs to the Store

([繁體中文](widgets-contributing.zh-TW.md))

The zerorgb Store distributes community HTML widgets (`widgets/<id>/`) and screen designs (`designs/<id>/`) through the signed `plugins-index` release channel. Submissions are reviewed via Pull Request.

---

## Folder Structure

### Widget (`widgets/<id>/`)

- `widget.json` (**required**): `id`, `name`, `author`, `version` (semver), `license`, `default_size` (`{ "w": ..., "h": ... }`), `min_size`, optional `aspect`, `fps`, `tags`, `min_app_version`, `params[]`
- `widget.html` (**required**): MiniJinja template
- `style.css` (optional): stylesheet
- `assets/` (optional): local images (`PNG`/`JPEG`/`WebP`/`SVG`) and fonts (`TTF`/`WOFF`/`WOFF2`)
- `preview.png` (optional, ≤ 1 MB; generated automatically by CI if omitted)
- `README.md` (optional, recommended for attribution notes)

### Design (`designs/<id>/`)

- `design.json` (**required**): `id`, `name`, `version` (semver), `author`, `license`, `targets` (e.g. `[{"width": 1920, "height": 480}, {"aspect": "wide"}]`), `background_color`, optional `background`, and `widgets[]` with normalized `0..1` coordinates
- `preview.png` (optional, ≤ 1 MB; generated automatically by CI if omitted)

If a design references custom HTML widgets, include those widget packages under `widgets/<id>/` in the same PR (or reference existing widgets already in `widgets/`).

---

## How to Submit a PR

1. Fork the repository and create a branch from `main`.
2. Add your package folder under `widgets/<id>/` and/or `designs/<id>/`.
   - Use lowercase letters, digits, `-`, or `_` for `<id>` (1–80 chars) and match the folder name.
   - Start at `"version": "1.0.0"` (or bump the semver `version` whenever you update an existing package).
3. Test locally with the same validator CI runs:
   ```powershell
   cargo run -p plugin-index -- validate --widgets widgets --designs designs
   ```
   Or build a local index:
   ```powershell
   cargo run -p plugin-index -- build --plugins plugins --widgets widgets --designs designs --out target/test-index
   ```
4. Open a Pull Request. The `plugins-index` workflow runs automatically on PRs touching `widgets/**` or `designs/**`.

---

## Review Checklist

Before submitting, check every item:

- [ ] **Compiles and renders:** Widgets compile and render without template/asset errors at both `default_size` and `min_size`; designs render at every declared target (`width`×`height` and `aspect`).
- [ ] **Responsive sizing:** Widgets use `%`, flex, or grid layout so they look right when placed or resized on any screen.
- [ ] **Safe paths & offline only:** No `..`, absolute paths, `http://`, `https://`, `file://`, or `data:` URLs over 1 MB.
- [ ] **No executables or scripts:** `.exe`, `.dll`, `.bat`, `.ps1`, `.sh`, `.js`, `.py`, etc. are rejected.
- [ ] **Size limits:** `preview.png` ≤ 1 MB (if provided); package zip and unpacked total ≤ 20 MB.
- [ ] **Version bumped:** Any edit to an existing package must increment its semver `version`.
- [ ] **License declared:** `license` in `widget.json` / `design.json` is non-empty and valid.

---

## License & Asset Rules

- **Permissive or open-content licenses only:** Use `CC0-1.0`, `MIT`, `Apache-2.0`, `CC-BY-4.0`, or a compatible open license in `license`.
- **Assets must be yours or freely licensed:** Every image, icon, and font in `assets/` (or `background`) must be your own original work or distributed under a compatible free license (CC0, MIT, SIL OFL for fonts, CC-BY with attribution in `README.md`).
- **No copyrighted third-party assets:** Do not submit vendor logos, proprietary fonts, copyrighted game/anime artwork, or scraped assets without permission.
