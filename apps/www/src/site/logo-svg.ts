import mark from "../../public/brand/logo.svg?raw";

/** The brand mark as an SVG document, every fill set to `fill` so it pastes in that colour. */
export function logoSvg(fill: string): string {
  const doc = new DOMParser().parseFromString(mark, "image/svg+xml");
  for (const element of doc.querySelectorAll("[fill]")) element.setAttribute("fill", fill);
  return new XMLSerializer().serializeToString(doc.documentElement);
}
