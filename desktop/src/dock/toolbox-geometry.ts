/** Capsule rectangle as fractions of the toolbox web view. */
export type CapsuleFraction = {
  x: number;
  y: number;
  width: number;
  height: number;
};

/** Transform that maps the full body onto the capsule, with transform-origin 0 0. */
export function capsuleTransform(
  capsule: CapsuleFraction | null | undefined,
  width: number,
  height: number,
): string | null {
  if (!capsule || !(width > 0) || !(height > 0)) return null;
  const { x, y, width: w, height: h } = capsule;
  if (![x, y, w, h].every(Number.isFinite) || w <= 0 || h <= 0) return null;
  return `translate3d(${x * width}px, ${y * height}px, 0) scale(${w}, ${h})`;
}

