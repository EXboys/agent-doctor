/** Snapshot of the toolbox page for the Windows/Linux overlay animation. */

function copyFormState(source: HTMLElement, clone: HTMLElement): void {
  const from = source.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(
    "input, textarea, select",
  );
  const to = clone.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(
    "input, textarea, select",
  );
  from.forEach((el, i) => {
    const target = to[i];
    if (!target) return;
    if (el instanceof HTMLTextAreaElement && target instanceof HTMLTextAreaElement) {
      target.textContent = el.value;
    } else if (el instanceof HTMLSelectElement && target instanceof HTMLSelectElement) {
      Array.from(target.options).forEach((option, k) => {
        option.toggleAttribute("selected", el.options[k]?.selected ?? false);
      });
    } else if (el instanceof HTMLInputElement && target instanceof HTMLInputElement) {
      target.setAttribute("value", el.value);
      target.toggleAttribute("checked", el.checked);
    }
  });
  const liveCanvas = source.querySelectorAll("canvas");
  clone.querySelectorAll("canvas").forEach((canvas, i) => {
    try {
      const img = document.createElement("img");
      img.src = liveCanvas[i].toDataURL("image/png");
      img.setAttribute("style", canvas.getAttribute("style") ?? "");
      img.width = canvas.clientWidth;
      img.height = canvas.clientHeight;
      canvas.replaceWith(img);
    } catch {
      /* tainted canvas: leave it blank */
    }
  });
  const liveScroll = [source, ...Array.from(source.querySelectorAll<HTMLElement>("*"))];
  const cloneScroll = [clone, ...Array.from(clone.querySelectorAll<HTMLElement>("*"))];
  liveScroll.forEach((el, i) => {
    const target = cloneScroll[i];
    if (!target || (el.scrollTop === 0 && el.scrollLeft === 0)) return;
    target.setAttribute("data-snap-scroll", String(i));
  });
}

function inlineStyleSheets(): string {
  let css = "";
  for (const sheet of Array.from(document.styleSheets)) {
    try {
      for (const rule of Array.from(sheet.cssRules)) css += rule.cssText + "\n";
    } catch {
      /* cross-origin sheet */
    }
  }
  return css;
}

async function inlineImages(clone: HTMLElement): Promise<void> {
  const images = Array.from(clone.querySelectorAll("img"));
  await Promise.all(
    images.map(async (img) => {
      const src = img.getAttribute("src");
      if (!src || src.startsWith("data:")) return;
      try {
        const response = await fetch(new URL(src, location.href));
        const blob = await response.blob();
        const data = await new Promise<string>((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(String(reader.result));
          reader.onerror = () => reject(reader.error);
          reader.readAsDataURL(blob);
        });
        img.setAttribute("src", data);
      } catch {
        /* leave the original source */
      }
    }),
  );
}

function scrollStyle(source: HTMLElement): string {
  const all = [source, ...Array.from(source.querySelectorAll<HTMLElement>("*"))];
  return all
    .map((el, i) =>
      el.scrollTop || el.scrollLeft
        ? '[data-snap-scroll="' + i + '"]{transform:translate(' + -el.scrollLeft + "px," + -el.scrollTop + "px)}"
        : "",
    )
    .join("");
}

/** PNG data URL of the current page, or null when it cannot be produced. */
export async function captureToolboxSnapshot(): Promise<string | null> {
  try {
    const source = document.documentElement;
    const width = source.clientWidth;
    const height = source.clientHeight;
    if (width < 2 || height < 2) return null;
    const clone = source.cloneNode(true) as HTMLElement;
    clone.querySelectorAll("script").forEach((node) => node.remove());
    clone.classList.remove("dock-unfold-prep", "dock-unfolding", "dock-folding");
    copyFormState(source, clone);
    await inlineImages(clone);
    const style = document.createElement("style");
    style.textContent = inlineStyleSheets() + scrollStyle(source);
    (clone.querySelector("head") ?? clone).appendChild(style);
    clone.setAttribute("xmlns", "http://www.w3.org/1999/xhtml");
    const xml = new XMLSerializer().serializeToString(clone);
    const svg =
      '<svg xmlns="http://www.w3.org/2000/svg" width="' + width + '" height="' + height +
      '"><foreignObject width="100%" height="100%">' + xml + "</foreignObject></svg>";
    const image = new Image();
    image.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg);
    await image.decode();
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    // A fully transparent result means the page did not render into the image.
    const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    let visible = false;
    for (let i = 3; i < pixels.length; i += 4 * 97) {
      if (pixels[i] !== 0) {
        visible = true;
        break;
      }
    }
    return visible ? canvas.toDataURL("image/png") : null;
  } catch {
    return null;
  }
}

