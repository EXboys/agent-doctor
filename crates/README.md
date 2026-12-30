# `crates/` Overview

English | [简体中文](README.zh-CN.md)

This directory contains the 10 Rust workspace crates shared by `cli/` and `desktop/src-tauri/`.

Per-crate details live in the top-level `//!` module doc comments of each crate's `src/lib.rs`, so documentation stays next to the code rather than drifting across separate READMEs.

## Dependency Layers

```
cli / desktop (Tauri)
  ├── agent-doctor-prompt   (→ core, repair, mcp)
  │     └── agent-doctor-repair   (→ core, mcp)
  │           └── agent-doctor-mcp   (→ core)
  ├── agent-doctor-computer (→ core, ocr)
  ├── agent-doctor-live     (→ core, voice)
  └── agent-doctor-cluster  (→ core)
        └── agent-doctor-core (→ proxy)
              ├── agent-doctor-proxy (leaf)
              ├── agent-doctor-voice (leaf)
              └── agent-doctor-ocr   (leaf)
```

## Crate Responsibilities & Boundaries

| Crate | Owns | Does Not Own | Internal Deps |
| --- | --- | --- | --- |
| `agent-doctor-core` | Runtime discovery, doctor diagnostic model, project workspace isolation, secret masking, computer-use prefs & 6-clock timing ledger, install/update, and edition gates | Direct Tauri UI, concrete repair playbooks, or OS input/capture | `proxy` |
| `agent-doctor-computer` | Desktop "computer hand": screenshots, change-driven frame buffer (`watch`), AX/UIA controls & exact `window_id` binding, input dispatch, privacy masking, and `generation`-based stop | Tauri dependency (host overlays and shortcuts are injected via `Hooks`) or LLM planning | `core`, `ocr` |
| `agent-doctor-live` | Provider-agnostic full-duplex live voice state machine, AEC-aware barge-in, change-driven screen frame contract, Doubao / Gemini Live adapters, and voice task handoff | Raw microphone capture hardware or desktop chat window state | `core`, `voice` |
| `agent-doctor-mcp` | Browser & computer-use MCP tool definitions and stdio server, Chrome CDP session management, `@eN` / `window_id` target resolution, and local `computer.sock` / pipe client | Direct OS screen recording or keyboard/mouse APIs in its own process (delegated to the running desktop app) | `core` |
| `agent-doctor-repair` | Repair playbooks, backup & rollback, deep diagnose, `official_agent` execution loop, instant local commands (`instant`), and high-risk `safety_gate` | Specific frontend views or unbacked edits to runtime config | `core`, `mcp` |
| `agent-doctor-prompt` | Ask / chat session orchestration, streaming events, warm sessions, external runtime backends (Claude/Codex/etc.) & built-in `doctor` backend, and switch-driven MCP wiring | Pre-send keyword or classifier gating that hides tools from the model (follows the Ask-as-shell boundary) | `core`, `repair`, `mcp` |
| `agent-doctor-cluster` | Multi-device local / LAN compute orchestration (Exo / MLX, LAN discovery, Team edition `local-cluster` provider) | Personal edition flows or general chat orchestration | `core` |
| `agent-doctor-proxy` | Resolves proxy & certificate env vars for child agent CLIs (explicit override → inherited → login shell → OS system proxy) | Running a proxy server, forwarding traffic, or reading user API keys | none |
| `agent-doctor-voice` | On-device audio & speech primitives (macOS / Windows speech recognition, synthesis, full-duplex audio streams, and AEC state) | Cloud realtime voice protocols or chat logic | none |
| `agent-doctor-ocr` | On-device image text recognition (macOS Vision / Windows OCR) for text-only models and custom-drawn app controls | Cloud image uploads or remote vision LLM inference | none |

## Conventions

- Keep this table, `README.zh-CN.md`, and the corresponding `src/lib.rs` `//!` header in sync when adding a crate or changing its responsibility or internal dependencies.
- Keep dependencies strictly one-way downward; never push desktop UI details into `crates/`.
