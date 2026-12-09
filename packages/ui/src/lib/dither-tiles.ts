import type { FillVariant } from "@haku/ui/lib/dither";

/**
 * Cells of a 4x4 ordered-dither tile that are inked, by texture. Checker-like Bayer
 * thresholds, so the texture reads as dither rather than stripes.
 */
export const DITHER_TILES: Record<
  Exclude<FillVariant, "solid">,
  readonly (readonly [number, number])[]
> = {
  dotted: [
    [0, 0],
    [2, 2],
  ],
  hatched: [
    [0, 0],
    [1, 1],
    [2, 2],
    [3, 3],
  ],
  gradient: [
    [0, 0],
    [2, 0],
    [1, 1],
    [3, 1],
    [0, 2],
    [2, 2],
    [1, 3],
    [3, 3],
  ],
};
