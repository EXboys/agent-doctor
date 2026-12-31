/** One timeline entry after folding consecutive repeats. `repeat` is 1 when it stands alone. */
export type MergedComputerStep<T> = T & { repeat: number };

type StepLike = { label: string; status: string };

/**
 * Fold consecutive steps that show the same label and the same status into one
 * entry with a repeat count (e.g. two "查看打开的软件" in a row become "×2").
 * Non-adjacent repeats, or neighbours whose status differs, stay separate.
 */
export function mergeConsecutiveComputerSteps<T extends StepLike>(
  steps: readonly T[],
): MergedComputerStep<T>[] {
  const merged: MergedComputerStep<T>[] = [];
  for (const step of steps) {
    const prev = merged[merged.length - 1];
    if (prev && prev.label.trim() === step.label.trim() && prev.status === step.status) {
      prev.repeat += 1;
      continue;
    }
    merged.push({ ...step, repeat: 1 });
  }
  return merged;
}
