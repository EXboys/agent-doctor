# Phase 3: L1 hot reload and L2 frontend bundles

## L1 (no Rust recompile)

Watched paths under `~/.agent-doctor/`:

- `custom/manifest.json` — UI tokens
- `custom/user.css` — free-form styles
- `custom/commands/*.md` — slash / quick commands
- `skills/**/SKILL.md` — global skills tree

The desktop debounces filesystem events (~350ms), validates the changed file, and emits:

- `l1-assets-reloaded` with `{ kind }` on success
- `l1-assets-reload-error` with a diagnostic on failure (last good UI state is kept)

Explicit reload: Tauri command `l1_reload_now_command`.

## L2 (frontend `dist` without Rust recompile)

Layout under `~/.agent-doctor/`:

- `frontend-releases/<gen-id>/` — immutable Vite `dist` copy
- `frontend-current.json` — `{ "active", "lkg" }`

Publish:

```bash
./scripts/publish-frontend.sh
# or
agent-doctor frontend publish --dist desktop/dist
```

Rollback:

```bash
agent-doctor frontend rollback-lkg
agent-doctor frontend use-bundled   # escape hatch → embedded frontendDist
```

Packaged builds (`custom-protocol` feature) serve staged HTML via the asset protocol; dev (`tauri:dev`) always uses Vite and ignores L2.