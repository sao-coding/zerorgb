# Contributing to zerorgb

Thank you for your interest in contributing to **zerorgb**!

## Setup, demo mode and checks

Prerequisites, running the app (with or without hardware) and the checks CI runs are in the README: [Development](README.md#development). Run [the checks](README.md#4-checks-same-as-ci) before opening a pull request.

## Versioning & Releasing (Knope + Changesets)

`zerorgb` uses [Knope](https://knope.tech/) with `.changeset/` files:

1. When your PR introduces a user-facing change or bug fix, add a changeset file in `.changeset/`:
   - Locally with Knope: `knope document-change`
   - Or create `.changeset/<short-name>.md` manually:
     ```markdown
     ---
     default: minor # or patch / major
     ---

     Short description of the change (#123)
     ```
2. Merging to `main` triggers `.github/workflows/version.yml`, which runs `knope prepare-release` to:
   - Bump `Cargo.toml`, `apps/zerorgb/package.json`, and `apps/zerorgb/src-tauri/tauri.conf.json`
   - Update `CHANGELOG.md` and `Cargo.lock`
   - Open or update the `chore(release): <version>` pull request
3. Merging the release PR tags `v<version>` and triggers `.github/workflows/release.yml` to build and publish the Windows NSIS installer, Portable ZIP, CLI ZIP, a `SHA256SUMS` file, and GitHub build provenance attestations.
