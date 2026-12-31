import assert from "node:assert/strict";
import {
  applyScopedModelToNewSession,
  clearRuntimeModelScopes,
  modelScopeKey,
  rebindSessionModelForRuntime,
  recallRuntimeModelSelection,
  recallScopedModel,
  releaseStaleModelScopes,
  rememberRuntimeModelSelection,
  resolveScopedModelForTurn,
  type SessionModelFields,
} from "../src/chat/model-scope";

function installMemoryStorage(): void {
  const bag = new Map<string, string>();
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (k: string) => (bag.has(k) ? bag.get(k)! : null),
      setItem: (k: string, v: string) => {
        bag.set(k, String(v));
      },
      removeItem: (k: string) => {
        bag.delete(k);
      },
      clear: () => {
        bag.clear();
      },
    },
  });
}

function test(name: string, fn: () => void): void {
  installMemoryStorage();
  clearRuntimeModelScopes();
  fn();
  clearRuntimeModelScopes();
  console.log(`ok - ${name}`);
}

test("switching runtime without an explicit selection clears bare model instead of inheriting", () => {
  const session: SessionModelFields = {
    runtime: "workbuddy",
    providerId: "native:workbuddy",
    providerTag: "native:workbuddy|native:workbuddy",
    model: "hy4std",
  };
  assert.equal(rebindSessionModelForRuntime(session, "deepseek-harness"), true);
  assert.equal(session.providerId, null);
  assert.equal(session.providerTag, null);
  assert.equal(session.model, "");
});

test("remembers and restores models independently per (runtime, provider)", () => {
  rememberRuntimeModelSelection("workbuddy", {
    providerId: "native:workbuddy",
    providerTag: "native:workbuddy|native:workbuddy",
    model: "hy4std",
  });
  rememberRuntimeModelSelection("deepseek-harness", {
    providerId: "custom-relay",
    providerTag: "custom-relay|relay.example",
    model: "my-custom-model",
  });

  assert.equal(recallScopedModel("workbuddy", "native:workbuddy"), "hy4std");
  assert.equal(recallScopedModel("deepseek-harness", "custom-relay"), "my-custom-model");
  assert.equal(modelScopeKey("DeepSeek-Harness", null), "deepseek-harness::__default__");

  const session: SessionModelFields = {
    runtime: "workbuddy",
    providerId: "native:workbuddy",
    model: "hy4std",
  };
  rebindSessionModelForRuntime(session, "deepseek-harness");
  session.runtime = "deepseek-harness";
  assert.equal(session.providerId, "custom-relay");
  assert.equal(session.model, "my-custom-model");

  rebindSessionModelForRuntime(session, "workbuddy");
  session.runtime = "workbuddy";
  assert.equal(session.providerId, "native:workbuddy");
  assert.equal(session.model, "hy4std");
});

test("new session stays unset when runtime has no explicit selection, and restores when one exists", () => {
  const freshDsh: SessionModelFields = { runtime: "deepseek-harness" };
  applyScopedModelToNewSession(freshDsh);
  assert.equal(freshDsh.providerId, undefined);
  assert.equal(freshDsh.model, undefined);

  rememberRuntimeModelSelection("deepseek-harness", {
    providerId: "p1",
    model: "deepseek-v4-pro",
  });
  const nextDsh: SessionModelFields = { runtime: "deepseek-harness" };
  applyScopedModelToNewSession(nextDsh);
  assert.equal(nextDsh.providerId, "p1");
  assert.equal(nextDsh.model, "deepseek-v4-pro");
});

test("preserves legacy same-runtime session models and never leaks across runtimes on send", () => {
  const legacySession: SessionModelFields = {
    runtime: "workbuddy",
    providerId: null,
    model: "hy4std",
  };
  assert.deepEqual(resolveScopedModelForTurn(legacySession, "workbuddy", null), {
    providerId: null,
    model: "hy4std",
  });
  assert.deepEqual(resolveScopedModelForTurn(legacySession, "deepseek-harness", null), {
    providerId: null,
    model: null,
  });

  rememberRuntimeModelSelection("deepseek-harness", {
    providerId: "relay-1",
    model: "custom-model-v2",
  });
  assert.deepEqual(resolveScopedModelForTurn(legacySession, "deepseek-harness", null), {
    providerId: "relay-1",
    model: "custom-model-v2",
  });
});

test("releases stale saved-provider scopes while keeping native account pins", () => {
  rememberRuntimeModelSelection("workbuddy", {
    providerId: "native:workbuddy",
    model: "hy4std",
  });
  rememberRuntimeModelSelection("deepseek-harness", {
    providerId: "old-provider",
    model: "old-model",
  });
  rememberRuntimeModelSelection("claude-code", {
    providerId: "new-provider",
    model: "new-model",
  });

  releaseStaleModelScopes("new-provider");

  assert.equal(recallRuntimeModelSelection("workbuddy")?.model, "hy4std");
  assert.equal(recallRuntimeModelSelection("deepseek-harness"), null);
  assert.equal(recallRuntimeModelSelection("claude-code")?.model, "new-model");
});
