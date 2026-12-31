/** Inline SVG icons for the island computer-control bar. */
export function createDropIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "16");
  svg.setAttribute("height", "16");
  svg.setAttribute("class", "island-computer-drop");
  svg.setAttribute("aria-hidden", "true");

  const body = document.createElementNS(ns, "path");
  body.setAttribute(
    "d",
    "M4.4 4.4c3.9.4 9.5 3.1 12.1 6.7 2.5 3.4 1.6 7.8-1.6 9.8-3.2 2-7.5 1-9.6-2.4C3 14.9 4 8.3 4.4 4.4Z",
  );
  body.setAttribute("fill", "currentColor");
  body.setAttribute("stroke", "rgba(255,255,255,0.75)");
  body.setAttribute("stroke-width", "1.4");
  body.setAttribute("stroke-linejoin", "round");

  const sheen = document.createElementNS(ns, "path");
  sheen.setAttribute("d", "M12.6 10.6c1.6 1.5 2.1 3.7 1.1 5.1");
  sheen.setAttribute("fill", "none");
  sheen.setAttribute("stroke", "rgba(255,255,255,0.5)");
  sheen.setAttribute("stroke-width", "1.6");
  sheen.setAttribute("stroke-linecap", "round");

  svg.append(body, sheen);
  return svg;
}

export function createGearIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  // Path + stroke extend past 0–20, especially the bottom teeth (y≈21.9).
  svg.setAttribute("viewBox", "-1 -1 22 24");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");

  const path = document.createElementNS(ns, "path");
  path.setAttribute(
    "d",
    "M8.4 2.5h3.2l.4 1.9c.5.16.96.39 1.4.68l1.82-.74 2.26 2.26-.74 1.82c.29.44.52.9.68 1.4l1.9.4v3.2l-1.9.4c-.16.5-.39.96-.68 1.4l.74 1.82-2.26 2.26-1.82-.74c-.44.29-.9.52-1.4.68l-.4 1.9H8.4l-.4-1.9c-.5-.16-.96-.39-1.4-.68l-1.82.74-2.26-2.26.74-1.82c-.29-.44-.52-.9-.68-1.4l-1.9-.4V8.4l1.9-.4c.16-.5.39-.96.68-1.4l-.74-1.82 2.26-2.26 1.82.74c.44-.29.9-.52 1.4-.68l.4-1.9Z",
  );
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.55");
  path.setAttribute("stroke-linejoin", "round");

  const center = document.createElementNS(ns, "circle");
  center.setAttribute("cx", "10");
  center.setAttribute("cy", "10");
  center.setAttribute("r", "2.6");
  center.setAttribute("fill", "none");
  center.setAttribute("stroke", "currentColor");
  center.setAttribute("stroke-width", "1.55");

  svg.append(path, center);
  return svg;
}

export function createMicIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("width", "13");
  svg.setAttribute("height", "13");
  svg.setAttribute("aria-hidden", "true");

  const capsule = document.createElementNS(ns, "rect");
  capsule.setAttribute("x", "7");
  capsule.setAttribute("y", "2.5");
  capsule.setAttribute("width", "6");
  capsule.setAttribute("height", "9.5");
  capsule.setAttribute("rx", "3");
  capsule.setAttribute("fill", "currentColor");

  const arc = document.createElementNS(ns, "path");
  arc.setAttribute("d", "M4.5 9.8a5.5 5.5 0 0 0 11 0M10 15.3V17.5M7.4 17.5h5.2");
  arc.setAttribute("fill", "none");
  arc.setAttribute("stroke", "currentColor");
  arc.setAttribute("stroke-width", "1.6");
  arc.setAttribute("stroke-linecap", "round");

  svg.append(capsule, arc);
  return svg;
}

export function createDuplexWaveIcon(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.9");
  path.setAttribute("stroke-linecap", "round");
  svg.append(path);
  return svg;
}
