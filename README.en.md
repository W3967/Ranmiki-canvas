# Ranmiki-canvas · Starry Canvas

[中文](README.md) | English

> An infinite canvas that lays out the whole AI creation process: reference images, lock lists,
> prompts, generation results, rejected drafts, and final picks all become nodes, connected by edges that
> record what referenced what and what generated what.
> All data stays on your machine. No accounts, no cloud sync.

A Windows desktop app (Tauri 2 + React + SQLite), built for character-consistency work:
import a character sheet as a template board, then generate every new image from the baseline
reference with a lock list attached. The lineage chain is always visible — when a generation
breaks character, go back to the original and regenerate instead of patching a bad image.

![Starry Canvas](assets/showcase.png)

## Features

- **Infinite canvas**: DOM nodes + SVG edges, wheel zoom, space-drag pan, box/multi-select, minimap, search
- **Node lineage**: image / text / generation nodes with reference edges; finals and rejects are clearly marked
- **Multiple canvases**: create / switch / rename / delete; one-click template board import (character-sheet zip → groups + lock list + edges)
- **Asset library**: import, tag, and search assets; drag onto the canvas to copy as an image node
- **TapNow-style operations**: plus-button reference generation, drag an edge to empty space to spawn a draft node, slotted reference images (numbered Image 1, Image 2, …), run a whole group at once
- **Consistency checklist**: check lock items before generating, verify them one by one before finalizing

## AI channels

- **Chat**: DeepSeek text channel (in-canvas chat drawer; text nodes can `@`-reference upstream nodes)
- **Image generation**: local ComfyUI, Doubao (Volcengine Ark) API, and the Doubao desktop client (driven via CDP, using membership perks / free quota)
- **Canvas MCP server**: let external agents (Claude / Doubao / Antigravity, etc.) read and write canvas nodes directly

API keys for every channel live only on your machine, encrypted with Windows DPAPI.
They never enter the repository or any cloud.

## Tech stack

- **Shell**: Tauri 2 (Rust + WebView2), NSIS packaging, single instance + system tray
- **Frontend**: React 19 + TypeScript + Vite + Tailwind CSS 4 + TanStack Query
- **Canvas**: hand-rolled (DOM nodes + SVG edges), no third-party canvas library
- **Data**: SQLite (rusqlite, bundled) + a file directory for media; originals never go into the database. Backups are zip files (database + media + manifest)

## Build from source

Prerequisites: Node.js, Rust (MSVC toolchain), and the WebView2 runtime (preinstalled on most Windows 10/11 systems).

```powershell
npm install
npm run desktop   # dev mode (tauri dev)
npm run package   # build the NSIS installer (tauri build)
```

## Data & privacy

- All canvas data, images, and settings live in the local app data directory; nothing syncs online
- API keys are DPAPI-encrypted at rest; only the current Windows user can decrypt them
- Network traffic happens only when you actively call an AI channel, and goes straight to that provider

## Development log

The technical plan and acceptance record for every feature card live in [`docs/`](docs/),
from P000 to P022 — the project's real development history, kept for reference (in Chinese).

## Related projects

- [dsh-workflow-form](https://github.com/W3967/dsh-workflow-form): a DeepSeek Harness sidebar plugin that plugs a local ComfyUI into the harness — import any API-format workflow and get a parameter form generated from the graph. Listed in the awesome-dsh-plugin marketplace.

## License

[MIT](LICENSE)
