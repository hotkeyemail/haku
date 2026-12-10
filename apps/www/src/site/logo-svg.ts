import mark from "../../public/brand/logo.svg?raw";

/**
 * The brand mark as an SVG document, its path filled with `fill` so it pastes in that colour. The
 * root keeps its own `fill="none"`, which is what keeps the mark's counters open.
 */
export function logoSvg(fill: string): string {
  const doc = new DOMParser().parseFromString(mark, "image/svg+xml");
  for (const path of doc.querySelectorAll("path")) path.setAttribute("fill", fill);
  return new XMLSerializer().serializeToString(doc.documentElement);
}
