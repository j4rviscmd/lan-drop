# lan-drop

[![CI](https://github.com/j4rviscmd/lan-drop/actions/workflows/ci.yml/badge.svg)](https://github.com/j4rviscmd/lan-drop/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/j4rviscmd/lan-drop)](https://github.com/j4rviscmd/lan-drop/releases/latest)
[![Built with Tauri](https://img.shields.io/badge/Tauri-2.0-FFC131?logo=tauri&logoColor=black)](https://tauri.app/)
[![License: MIT](https://img.shields.io/github/license/j4rviscmd/lan-drop)](./LICENSE)

Windows ⇄ iPhone file transfer app built with Tauri 2.0. See [DESIGN.md](./DESIGN.md) for the architecture.

## Installation

Download the latest installer: [lan-drop-setup.exe](https://github.com/j4rviscmd/lan-drop/releases/latest/download/lan-drop-setup.exe)

## Development

### Frontend stack

React 19 + TypeScript + Vite 6 + Tailwind CSS v4, with [ObsidianUI](https://www.obsidianui.dev/) components (shadcn-style copy-paste registry, MIT).

```bash
npm install
npm run tauri dev
```

`npm run build` type-checks and bundles the frontend into `dist/` (wired to Tauri via `src-tauri/tauri.conf.json`).

### Lint and formatting

- `npm run lint` — [Biome](https://biomejs.dev/) lint over the frontend (strict: warnings fail).
- `npm test` — [Vitest](https://vitest.dev/) unit tests over the frontend (`src/lib/*.test.ts`).
- `npm run check:i18n` — verifies the `src/i18n/` catalogs have identical key counts, matching `{{placeholder}}` variables, and no empty translations.
- `npm run format` — Biome format; `cargo fmt` (in `src-tauri/`) covers the Rust side.
- A pre-commit hook (`.githooks/pre-commit`, enabled automatically via the `prepare` script) runs the i18n check and both formatters, then stages the result before every commit.

### CI

CI (`.github/workflows/ci.yml`) runs five parallel jobs: `frontend` (lint, frontend unit tests, i18n catalog check, build), `lint` (`cargo fmt --check` + `cargo clippy -D warnings`), `test` (`cargo test`), `gitleaks` (full-history secret scan), and `audit` (`npm audit` + `cargo audit`). `.github/workflows/pr-title.yml` separately validates PR titles as Conventional Commits (squash-merged titles become release-please changelog entries).

## Releases

[release-please](https://github.com/googleapis/release-please) automates versioning: merging `feat:`/`fix:` PRs into `main` opens a `chore(main): release X.Y.Z` PR that bumps `src-tauri/tauri.conf.json` (the app's version source of truth — `package.json` and `src-tauri/Cargo.toml` stay unmanaged to keep `Cargo.lock` consistent with `--locked` CI) and updates `CHANGELOG.md`. Merging that release PR creates the `vX.Y.Z` tag and GitHub Release, then dispatches `.github/workflows/publish.yml`, which builds the Windows NSIS installer and attaches it under both the versioned name (`lan-drop_X.Y.Z_x64-setup.exe`) and a stable `lan-drop-setup.exe` copy (for permalink links like `releases/latest/download/lan-drop-setup.exe`). `publish.yml` can also be run manually from the Actions tab to re-publish any tag.

The installer is also signed for the built-in auto-updater: `publish.yml` uploads the `*.sig` signature and a `latest.json` manifest, and the app checks `releases/latest/download/latest.json` on every startup, force-updating (download → install → relaunch) whenever a newer version is published.

## License

MIT — see [LICENSE](./LICENSE).
