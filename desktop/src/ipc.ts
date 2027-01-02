//! Desktop command contract barrel. All Tauri command names live in `src/ipc/*.ts`.
//!
//! Argument fields use the camelCase Tauri sends. Result fields stay in the
//! serde shape declared in `types.ts`. `desktop/src-tauri` checks `src/ipc/*.ts`
//! against `generate_handler!`.

export * from "./ipc/chat";
export * from "./ipc/settings";
export * from "./ipc/island";
export * from "./ipc/dock";
export * from "./ipc/repair";
export * from "./ipc/providers";
export * from "./ipc/workspace";
export * from "./ipc/teamups";
export * from "./ipc/computer";
export * from "./ipc/voice";
export * from "./ipc/cluster";
export * from "./ipc/memory-sync";
export * from "./ipc/self-opt";
