/**
 * Pure frontend helpers for the resident brain & specialist roster.
 * Authoritative state lives in Rust (`settings.db` via `proactive_brain_config_*`).
 */

import type {
  BrainConfig,
  DispatchDecision,
  DispatchTaskKind,
  SpecialistSlot,
} from "../../ipc";

export const DEFAULT_BRAIN_RUNTIME = "doctor";

export function defaultBrainConfig(): BrainConfig {
  return {
    brainRuntime: DEFAULT_BRAIN_RUNTIME,
    brainModel: null,
    defaultWorkerRuntime: null,
    specialists: [],
    rememberOutcomes: true,
  };
}

export function taskKindLabel(kind: DispatchTaskKind, zh: boolean): string {
  if (zh) {
    switch (kind) {
      case "coding":
        return "写代码";
      case "research":
        return "查资料";
      case "computer":
        return "操作电脑";
      case "ops":
        return "诊断与修复";
      default:
        return "日常对话";
    }
  }
  switch (kind) {
    case "coding":
      return "Coding";
    case "research":
      return "Research";
    case "computer":
      return "Computer use";
    case "ops":
      return "Diagnose & repair";
    default:
      return "General";
  }
}

export function upsertSpecialistSlot(
  config: BrainConfig,
  slot: SpecialistSlot,
): BrainConfig {
  const id = slot.id.trim();
  const nextSlot: SpecialistSlot = {
    ...slot,
    id,
    label: slot.label.trim() || id,
    runtime: slot.runtime.trim() || DEFAULT_BRAIN_RUNTIME,
    model: slot.model?.trim() || null,
    fallbackRuntime: slot.fallbackRuntime?.trim() || null,
  };
  const idx = config.specialists.findIndex((item) => item.id === id);
  const specialists =
    idx >= 0
      ? config.specialists.map((item, i) => (i === idx ? nextSlot : item))
      : [...config.specialists, nextSlot];
  return { ...config, specialists };
}

export function removeSpecialistSlot(config: BrainConfig, id: string): BrainConfig {
  return {
    ...config,
    specialists: config.specialists.filter((item) => item.id !== id),
  };
}

/** One plain sentence explaining who will handle a dispatched task. */
export function describeDispatchDecision(
  decision: DispatchDecision,
  runtimeDisplayName: string,
  zh: boolean,
): string {
  const name = runtimeDisplayName.trim() || decision.runtime;
  if (zh) {
    if (decision.fellBack) {
      return `原定助手当前不可用，这次改由 ${name} 接手。`;
    }
    return `这件事会交给 ${name} 处理。`;
  }
  if (decision.fellBack) {
    return `The preferred assistant is unavailable, so ${name} will handle this one.`;
  }
  return `${name} will handle this task.`;
}
