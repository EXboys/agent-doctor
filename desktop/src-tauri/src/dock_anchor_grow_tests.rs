use super::*;
use objc2_foundation::NSSize;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn map(t: Transform3D, bounds: NSRect, anchor: NSPoint, x: f64, y: f64) -> (f64, f64) {
    let px = bounds.origin.x + anchor.x * bounds.size.width;
    let py = bounds.origin.y + anchor.y * bounds.size.height;
    (
        t.m[0] * (x - px) + px + t.m[12],
        t.m[5] * (y - py) + py + t.m[13],
    )
}

#[test]
fn unfold_starts_exactly_on_the_live_capsule() {
    let target = rect(18.0, 60.0, 420.0, 800.0);
    let bounds = rect(0.0, 0.0, 420.0, 800.0);
    let capsules = [
        (18.0, 570.0),   // top-left
        (18.0, 68.0),    // bottom-left
        (300.0, 320.0),  // middle-left
        (1400.0, 570.0), // top-right
        (1400.0, 68.0),  // bottom-right
    ];
    for (cx, cy) in capsules {
        for flipped in [false, true] {
            for anchor in [NSPoint::new(0.0, 0.0), NSPoint::new(0.5, 0.5)] {
                let capsule = rect(cx, cy, 56.0, 282.0);
                let t = collapsed_transform(target, capsule, bounds, anchor, flipped);
                let dx = cx - target.origin.x;
                let dy = if flipped {
                    860.0 - (cy + 282.0)
                } else {
                    cy - 60.0
                };
                let a = map(t, bounds, anchor, 0.0, 0.0);
                let b = map(t, bounds, anchor, 420.0, 800.0);
                for (actual, expected) in
                    [(a.0, dx), (a.1, dy), (b.0, dx + 56.0), (b.1, dy + 282.0)]
                {
                    assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
                }
            }
        }
    }
}
