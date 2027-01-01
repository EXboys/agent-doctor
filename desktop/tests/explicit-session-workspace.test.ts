/**
 * Run from desktop/: node --import tsx tests/explicit-session-workspace.test.ts
 */
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import type { WorkspaceDoc } from '../src/ask-resources';
import type { ChatSession } from '../src/chat/types';

const storage = new Map<string, string>();
Object.defineProperty(globalThis, 'localStorage', {
  configurable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  },
});

const calls: Array<{ cmd: string; args: unknown }> = [];
Object.defineProperty(globalThis, 'window', {
  configurable: true,
  value: {
    __TAURI_INTERNALS__: {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args });
        return { runtime: 'codex', method: 'terminal', cwd: '/home/user', target: '', detail: '', workspace_unbound: true };
      },
    },
    navigator: { userAgent: 'test' },
  },
});

async function main() {
  const {
    explicitSessionWorkspacePath,
    nativeSessionOpenedMessage,
    nativeSessionWorkspace,
    sessionWorkspacePath,
  } = await import('../src/chat/session-workspace');

  const doc: WorkspaceDoc = {
    active: 'active',
    workspaces: {
      active: { path: '/local/active' },
      bound: { path: '  /local/bound  ' },
      empty: { path: '   ' },
      'lan-host::remote': { path: '/local/active', hostId: 'lan-host' },
      'lan-host::unmarked': { path: '/remote/project' },
      hosted: { path: '/local/active', hostId: 'lan-host' },
      remotePath: { path: 'lan-host::/remote/project' },
    },
  };
  const session = (workspaceName?: string | null) => ({ workspaceName }) as ChatSession;

  // An explicit local binding wins over the active project.
  assert.equal(explicitSessionWorkspacePath(session('bound'), doc), '/local/bound');
  assert.equal(explicitSessionWorkspacePath(session('  bound '), doc), '/local/bound');
  assert.deepEqual(nativeSessionWorkspace(session('bound'), doc), {
    cwd: '/local/bound',
    fallbackToActiveWorkspace: false,
  });
  assert.equal(sessionWorkspacePath(session('bound'), doc), '/local/bound');

  // Unbound chats still group under the active project in the sidebar only.
  for (const name of [undefined, null, '', '   ']) {
    assert.equal(sessionWorkspacePath(session(name), doc), '/local/active');
    assert.equal(explicitSessionWorkspacePath(session(name), doc), null);
    assert.deepEqual(nativeSessionWorkspace(session(name), doc), {
      cwd: null,
      fallbackToActiveWorkspace: false,
    });
  }
  const noActive: WorkspaceDoc = { active: null, workspaces: doc.workspaces };
  assert.equal(sessionWorkspacePath(session(null), noActive), '/local/active');
  assert.equal(explicitSessionWorkspacePath(session(null), noActive), null);

  // Remote keys are rejected even when their path happens to equal a local project.
  for (const name of [
    'lan-host::remote',
    'lan-host::unmarked',
    'lan-host::missing',
    'hosted',
    'remotePath',
    'deleted',
    'empty',
    'constructor',
    '__proto__',
  ]) {
    assert.equal(explicitSessionWorkspacePath(session(name), doc), null, name);
    assert.deepEqual(nativeSessionWorkspace(session(name), doc), {
      cwd: null,
      fallbackToActiveWorkspace: false,
    });
  }
  assert.equal(explicitSessionWorkspacePath(session('bound'), null), null);

  for (const method of ['app', 'terminal', 'deep-link'] as const) {
    assert.equal(
      nativeSessionOpenedMessage({ method, cwd: '/home/user', workspace_unbound: true }),
      'chat.terminalOpenedPickProject',
    );
    assert.equal(
      nativeSessionOpenedMessage({ method, cwd: '/local/bound' }),
      'chat.terminalOpened',
    );
  }
  assert.equal(
    nativeSessionOpenedMessage({ method: 'app', cwd: '' }),
    'chat.terminalOpenedPickProject',
  );

  const { openSession } = await import('../src/ipc/chat');
  await openSession({ runtime: 'codex', ...nativeSessionWorkspace(session(null), doc), prompt: null });
  assert.equal(calls.length, 1);
  assert.equal(calls[0]!.cmd, 'open_session_command');
  assert.deepEqual(calls[0]!.args, {
    runtime: 'codex',
    cwd: null,
    fallbackToActiveWorkspace: false,
    prompt: null,
  });

  // Both chat entry points use the explicit binding and the shared receipt message.
  const source = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');
  const chat = source('../src/chat.ts');
  const start = chat.indexOf('export async function openTerminal(');
  assert.ok(start >= 0);
  const openTerminal = chat.slice(start, chat.indexOf('export async function cancelAsk', start));
  assert.match(openTerminal, /nativeSessionWorkspace\(activeSession\(\), chatState\.workspaceDoc\)/);
  assert.doesNotMatch(openTerminal, /sessionWorkspacePath/);
  assert.match(openTerminal, /nativeSessionOpenedMessage\(report\)/);
  assert.match(
    source('../src/chat-wire.ts'),
    /currentCwd: \(\) => explicitSessionWorkspacePath\(activeSession\(\), chatState\.workspaceDoc\)/,
  );
  assert.match(source('../src/chat/chat-failure-ui.ts'), /fallbackToActiveWorkspace: false/);

  console.log('explicit-session-workspace: ok');
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
