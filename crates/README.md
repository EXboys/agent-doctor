# `crates/` Overview

English | [简体中文](README.zh-CN.md)

This directory contains the 11 Rust workspace crates shared by `cli/` and `desktop/src-tauri/`.

Per-crate details live in the top-level `//!` module doc comments of each crate's `src/lib.rs`, so documentation stays next to the code rather than drifting across separate READMEs.

## Dependency Layers

```
cli / desktop (Tauri)
  ├── agent-doctor-prompt   (→ core, repair, kernel, mcp)
  │     └── agent-doctor-repair   (→ core, kernel)
  │           └── agent-doctor-kernel (→ core, mcp)
  │                 └── agent-doctor-mcp   (→ core)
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
| `agent-doctor-kernel` | Generic multi-surface execution kernel (`official_agent` loop, `instant` local commands, `safety_gate`), LLM client/streaming & tool definitions (`llm`), local/browser/computer tool executor (`tools`), and `browser_tools_gate` | Repair playbooks, backup/rollback workflows, or desktop UI views | `core`, `mcp` |
| `agent-doctor-repair` | Repair playbooks, backup & rollback, repair planner, and deep diagnose orchestration (re-exports `official_agent` from `kernel` for compatibility) | Generic multi-surface agent loop internals or specific frontend views | `core`, `kernel` |
| `agent-doctor-prompt` | Ask / chat session orchestration, streaming events, warm sessions, external runtime backends (Claude/Codex/etc.) & built-in `doctor` backend, and switch-driven MCP wiring | Pre-send keyword or classifier gating that hides tools from the model (follows the Ask-as-shell boundary) | `core`, `kernel`, `repair`, `mcp` |
| `agent-doctor-cluster` | Multi-device local / LAN compute orchestration (Exo / MLX, LAN discovery, Team edition `local-cluster` provider) | Personal edition flows or general chat orchestration | `core` |
| `agent-doctor-proxy` | Resolves proxy & certificate env vars for child agent CLIs (explicit override → inherited → login shell → OS system proxy) | Running a proxy server, forwarding traffic, or reading user API keys | none |
| `agent-doctor-voice` | On-device audio & speech primitives (macOS / Windows speech recognition, synthesis, full-duplex audio streams, and AEC state) | Cloud realtime voice protocols or chat logic | none |
| `agent-doctor-ocr` | On-device image text recognition (macOS Vision / Windows OCR) for text-only models and custom-drawn app controls | Cloud image uploads or remote vision LLM inference | none |

## Three-Layer Context & Experience Boundary

Lightweight desktop context, `app_hints.rs` (`agent-doctor-computer`), and `core/skills` (`agent-doctor-core`) serve distinct lifecycles and keep strict separation of concerns:

| Dimension | Lightweight Desktop Context | Hint Layer (`app_hints.rs`) | Skills Layer (`core/skills`) |
| --- | --- | --- | --- |
| Question Answered | What is the user looking at right now and just moments ago? (live scene facts) | How do we operate this app reliably? (interaction feel) | What playbook solves this kind of task? (reusable workflow) |
| What It Stores | Window titles, accessibility-tree plain text, errors / visible page content | `sparse_ax` flags, reliable shortcuts/menus, `avoid` pitfalls, frequent action sequences | Parameterized, named, user-visible reusable SOPs |
| Trigger Source | Passive observation (window switches, page views, errors) | Success/failure feedback while an agent runs computer-use actions | Distilled after the same multi-step flow succeeds ≥3 times, or explicitly saved by the user |
| Lifecycle | Very short (1–2 hour rolling expiry), ephemeral | Long-lived implicit cache, aggregated per app and self-correcting | Long-lived explicit asset, reused across sessions |
| Core Value | Eliminates manual screenshots, copying error text, and re-explaining context | Reduces misclicks and retries, auto-decides whether to run parallel OCR | Solves a recurring workflow once and compounds on every future run |

## Conventions

- Keep this table, `README.zh-CN.md`, and the corresponding `src/lib.rs` `//!` header in sync when adding a crate or changing its responsibility or internal dependencies.
- Keep dependencies strictly one-way downward; never push desktop UI details into `crates/`.
