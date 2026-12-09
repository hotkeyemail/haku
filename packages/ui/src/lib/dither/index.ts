// Derived from dithercn (MIT). See THIRD_PARTY_NOTICES.md.
export {
  BAYER_2,
  BAYER_4,
  BAYER_8,
  BLUE_NOISE_64,
  getThresholdMap,
} from "@haku/ui/lib/dither/matrices";
export type { DitherMatrix, ThresholdMap } from "@haku/ui/lib/dither/matrices";

export { cssColor, DITHER_COLOR_NAMES, DITHER_COLORS, MOTION } from "@haku/ui/lib/dither/tokens";
export type { DitherColor, DitherColorName } from "@haku/ui/lib/dither/tokens";

export {
  BLOOM_LEVELS,
  BLOOMS,
  bloomFilter,
  ditherRamp,
  FILL_VARIANTS,
  fillStyle,
  fillTile,
  SERIES_COLORS,
  seriesColor,
} from "@haku/ui/lib/dither/style";
export type {
  Bloom,
  FillEdge,
  FillStyleOptions,
  FillTile,
  FillVariant,
  RampOptions,
  RampTile,
} from "@haku/ui/lib/dither/style";

export { usePrefersReducedMotion } from "@haku/ui/lib/dither/motion";

export { FillPattern } from "@haku/ui/lib/dither/fill";
export type { FillPatternProps, FillRamp } from "@haku/ui/lib/dither/fill";

export { DitherPattern, ditherMask, ditherPath } from "@haku/ui/lib/dither/pattern";
export type { DitherMaskOptions, DitherPatternProps } from "@haku/ui/lib/dither/pattern";
