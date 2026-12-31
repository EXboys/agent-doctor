import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type PlayPayload = {
  id: number;
  mode: "unfold" | "fold";
  image: string;
  x: number;
  y: number;
  w: number;
  h: number;
  cx: number;
  cy: number;
  cw: number;
  ch: number;
};

const shot = document.getElementById("shot") as HTMLImageElement;
let current = 0;

function collapsed(p: PlayPayload): string {
  const sx = p.cw / p.w;
  const sy = p.ch / p.h;
  return "translate3d(" + (p.cx - p.x) + "px, " + (p.cy - p.y) + "px, 0) scale(" + sx + ", " + sy + ")";
}

async function play(p: PlayPayload): Promise<void> {
  current = p.id;
  shot.getAnimations().forEach((a) => a.cancel());
  shot.style.left = p.x + "px";
  shot.style.top = p.y + "px";
  shot.style.width = p.w + "px";
  shot.style.height = p.h + "px";
  if (shot.src !== p.image) {
    shot.src = p.image;
    try {
      await shot.decode();
    } catch {
      /* show whatever decoded */
    }
  }
  if (current !== p.id) return;
  const small = collapsed(p);
  const full = "none";
  const unfold = p.mode === "unfold";
  const animation = shot.animate(
    unfold
      ? [
          { transform: small, opacity: 0 },
          { transform: full, opacity: 1 },
        ]
      : [
          { transform: full, opacity: 1 },
          { transform: small, opacity: 0 },
        ],
    {
      duration: unfold ? 220 : 180,
      easing: "cubic-bezier(0.22, 1, 0.36, 1)",
      fill: "both",
    },
  );
  try {
    await animation.finished;
  } catch {
    return;
  }
  if (current === p.id) void invoke("dock_toolbox_overlay_done", { id: p.id }).catch(() => {});
}

void listen<PlayPayload>("toolbox-overlay-play", (event) => {
  void play(event.payload);
}).then(() => invoke("dock_toolbox_overlay_ready").catch(() => {}));

void listen<number>("toolbox-overlay-cancel", (event) => {
  if (event.payload !== current) return;
  current = 0;
  shot.getAnimations().forEach((a) => a.cancel());
});

