import assert from "node:assert/strict";
import { capsuleTransform } from "../src/dock/toolbox-geometry";

function mapped(capsule: { x: number; y: number; width: number; height: number }) {
  const transform = capsuleTransform(capsule, 420, 800);
  assert.ok(transform);
  const match = /^translate3d\(([-\d.e]+)px, ([-\d.e]+)px, 0\) scale\(([-\d.e]+), ([-\d.e]+)\)$/.exec(transform);
  assert.ok(match, transform);
  const [tx, ty, sx, sy] = match.slice(1).map(Number);
  return { tx, ty, sx, sy };
}

const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-6, String(a) + " != " + String(b));

for (const left of [0, 364]) {
  for (const top of [0, 259, 518]) {
    const capsule = { x: left / 420, y: top / 800, width: 56 / 420, height: 282 / 800 };
    const { tx, ty, sx, sy } = mapped(capsule);
    near(tx, left);
    near(ty, top);
    near(tx + 420 * sx, left + 56);
    near(ty + 800 * sy, top + 282);
  }
}

// A toolbox beside other windows can start from a capsule outside its own area.
near(mapped({ x: -0.2, y: 1.1, width: 0.1, height: 0.2 }).tx, -84);

assert.equal(capsuleTransform(null, 420, 800), null);
assert.equal(capsuleTransform({ x: 0, y: 0, width: 0, height: 1 }, 420, 800), null);
assert.equal(capsuleTransform({ x: NaN, y: 0, width: 1, height: 1 }, 0, 800), null);

console.log("toolbox geometry ok");
