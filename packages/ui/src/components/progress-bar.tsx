"use client";

// Derived from dithercn (MIT). See THIRD_PARTY_NOTICES.md.

import { useId } from "react";
import type { ComponentProps, CSSProperties, ReactNode } from "react";

import { bloomFilter, cssColor, fillStyle, MOTION, SERIES_COLORS } from "@haku/ui/lib/dither";
import type { Bloom, DitherColor, FillVariant } from "@haku/ui/lib/dither";
import { cn } from "@haku/ui/lib/utils";
import { Skeleton } from "@haku/ui/components/skeleton";
import { textVariants } from "@haku/ui/components/text";

/** One part of a stacked bar, such as one file type in a storage quota. */
export interface ProgressPart {
  /** Name in the legend and for screen readers. */
  label: string;
  /** Size of the part, in the same units as `max`. */
  value: number;
  /** Colour: a palette name or any CSS colour. Default: the next palette colour. */
  color?: DitherColor;
  /** Texture of this part. Default: the bar's `fill`. */
  fill?: FillVariant;
}

interface ProgressShared {
  /** What is in progress. Shown above the bar and used as its accessible name. */
  label: string;
  /** The value that means done (or the capacity, for parts). Default 100. */
  max?: number;
  /** Text for the readout and screen readers. Default: the percentage. */
  valueText?: string;
  /** Keep the label and readout for screen readers only. Default false. */
  hideLabel?: boolean;
  /** Texture of the fill: `gradient` (densest at the leading edge), `dotted`, `hatched` or `solid`. Default `gradient`. */
  fill?: FillVariant;
  /** Colour of the fill and track: a palette name or any CSS colour. Default `ink`. */
  color?: DitherColor;
  /** Soft glow in the fill's colour: `off`, `low` or `high`. Default `off`. */
  bloom?: Bloom;
  /** Split the bar into this many blocks with a one-cell gap, like a step meter. Default: one continuous bar. */
  segments?: number;
  /** Grow to the value on mount and ease between values. Default true; off under reduced motion. */
  animate?: boolean;
  /** Dither cell in CSS pixels. Default `--dither-cell`. */
  cell?: number;
}

/** One value from 0 to `max`, or indeterminate when `value` is left out. */
export interface SingleProgressProps extends ProgressShared {
  /** Progress from 0 to `max`. Leave it out (or pass null) for an indeterminate bar. */
  value?: number | null;
  parts?: never;
  unit?: never;
}

/** Several parts stacked left to right, with a legend under the bar. */
export interface StackedProgressProps extends ProgressShared {
  /** The parts, left to right. Their sum is the total against `max`. */
  parts: readonly ProgressPart[];
  /** Shown after each part's value in the legend, such as `" GB"`. */
  unit?: string;
  value?: never;
}

export type ProgressBarProps = Omit<ComponentProps<"div">, "children"> &
  (SingleProgressProps | StackedProgressProps);

/** Bar height in cells. One height only, so bars stay legible and consistent. */
const ROWS = 4;

/** Length of the gradient's fade, in cells, behind the leading edge. */
const FADE_CELLS = 36;

const clamp01 = (value: number) => Math.min(1, Math.max(0, value));

const cellLength = (cell: number | undefined) =>
  cell === undefined ? "var(--dither-cell)" : `${cell}px`;

const times = (cell: string, count: number) => `calc(${cell} * ${count})`;

/** A tiled mask that cuts the bar into `segments` blocks one cell apart. */
const segmentMask = (segments: number | undefined, cell: string): CSSProperties => {
  if (segments === undefined || segments < 2) {
    return {};
  }
  const image = `linear-gradient(90deg, #000 calc(100% - ${cell}), transparent 0)`;
  const size = `calc((100% + ${cell}) / ${Math.round(segments)}) 100%`;
  return {
    WebkitMaskImage: image,
    WebkitMaskRepeat: "repeat-x",
    WebkitMaskSize: size,
    maskImage: image,
    maskRepeat: "repeat-x",
    maskSize: size,
  };
};

/**
 * A filled run of the bar: the texture, plus a one-cell solid cap on the
 * leading edge so the value reads exactly even in sparse textures.
 */
const FillRun = ({
  fill,
  color,
  cell,
  cap,
  tail = 5 / 16,
}: {
  fill: FillVariant;
  color: DitherColor;
  cell: string;
  cap: boolean;
  /** Coverage at the far end of the gradient fade. */
  tail?: number;
}) => (
  <>
    <div
      className="absolute inset-0"
      style={fillStyle(fill, {
        cell,
        color,
        edge: "right",
        from: 1,
        length: FADE_CELLS,
        to: tail,
      })}
    />
    {cap && fill !== "solid" ? (
      <div
        className="absolute inset-y-0 right-0"
        style={{ backgroundColor: cssColor(color), width: cell }}
      />
    ) : null}
  </>
);

const growClass = (animate: boolean) =>
  animate ? "transition-[width] motion-reduce:transition-none starting:w-0" : "";

const growStyle = (animate: boolean): CSSProperties =>
  animate
    ? {
        transitionDuration: `${MOTION.slow}ms`,
        transitionTimingFunction: MOTION.ease,
      }
    : {};

interface StackedPart extends ProgressPart {
  color: DitherColor;
  share: number;
}

/** Parts with their colours and shares of `max`, clipped to the track. */
const stackParts = ({ parts, max }: { parts: readonly ProgressPart[]; max: number }) => {
  let room = 1;
  return parts.map((part, index): StackedPart => {
    const share = Math.min(room, clamp01(Math.max(0, part.value) / max));
    room -= share;
    return {
      ...part,
      color: part.color ?? SERIES_COLORS[index % SERIES_COLORS.length] ?? "ink",
      share,
    };
  });
};

/** The stacked parts, left to right, a cell apart. */
const Parts = ({
  parts,
  fill,
  cell,
  bloom,
  animate,
}: {
  parts: readonly StackedPart[];
  fill: FillVariant;
  cell: string;
  bloom: Bloom;
  animate: boolean;
}) => (
  <div className="absolute inset-0 flex">
    {parts.map((part) =>
      part.share > 0 ? (
        <div
          key={part.label}
          className={cn("relative h-full shrink-0", growClass(animate))}
          style={{ width: `${part.share * 100}%`, ...growStyle(animate) }}
        >
          <div
            className="absolute inset-y-0 left-0"
            style={{
              filter: bloomFilter(part.color, bloom),
              right: cell,
            }}
          >
            <FillRun fill={part.fill ?? fill} color={part.color} cell={cell} cap />
          </div>
        </div>
      ) : null,
    )}
  </div>
);

/** Swatch, label and value for each part, under a stacked bar. */
const PartsLegend = ({
  parts,
  formatValue,
}: {
  parts: readonly StackedPart[];
  formatValue: (value: number) => string;
}) => (
  <ul className="flex flex-wrap gap-x-4 gap-y-1">
    {parts.map((part) => (
      <li
        key={part.label}
        className={cn(textVariants({ size: "xs", tone: "muted" }), "flex items-center gap-1.5")}
      >
        <span
          aria-hidden="true"
          className="size-2 shrink-0"
          style={{ background: cssColor(part.color) }}
        />
        <span className={textVariants({ tone: "foreground" })}>{part.label}</span>
        <span className="font-mono tabular-nums">{formatValue(part.value)}</span>
      </li>
    ))}
  </ul>
);

const number = new Intl.NumberFormat("en", { maximumFractionDigits: 1 });

/** Aria value props for a determinate or indeterminate bar. */
const ariaValues = ({
  determinate,
  current,
  max,
  readout,
  valueText,
}: {
  determinate: boolean;
  current: number;
  max: number;
  readout: string;
  valueText: string | undefined;
}) =>
  determinate
    ? {
        "aria-valuemax": max,
        "aria-valuemin": 0,
        "aria-valuenow": current,
        "aria-valuetext": readout,
      }
    : { "aria-valuetext": valueText };

/** The bar itself: track, then the fill, parts or comet, cut into segments. */
const Track = ({
  ratio,
  parts,
  fill,
  color,
  bloom,
  segments,
  animate,
  cell,
  cellPx,
}: {
  ratio: number | null;
  parts: readonly StackedPart[] | null;
  fill: FillVariant;
  color: DitherColor;
  bloom: Bloom;
  segments: number | undefined;
  animate: boolean;
  cell: string;
  cellPx: number | undefined;
}) => {
  let content: ReactNode = null;
  if (parts !== null) {
    content = <Parts parts={parts} fill={fill} cell={cell} bloom={bloom} animate={animate} />;
  } else if (ratio !== null) {
    content = (
      <div
        className={cn("absolute inset-y-0 left-0", growClass(animate))}
        style={{
          filter: bloomFilter(color, bloom),
          width: `${ratio * 100}%`,
          ...growStyle(animate),
        }}
      >
        <FillRun fill={fill} color={color} cell={cell} cap={ratio > 0} />
      </div>
    );
  }
  return (
    <div aria-hidden="true" className="relative">
      <div
        className="relative w-full overflow-hidden"
        style={{
          height: times(cell, ROWS),
          ...segmentMask(segments, cell),
        }}
      >
        {ratio === null && parts === null ? (
          // Indeterminate: the same dither sweep as Skeleton, across the whole track.
          <Skeleton shape="block" className="absolute inset-0" color={color} cell={cellPx ?? 3} />
        ) : (
          <div
            className="absolute inset-0"
            style={{
              backgroundColor: `color-mix(in oklab, ${cssColor(parts === null ? color : "grey")} 16%, transparent)`,
            }}
          />
        )}
        {content}
      </div>
    </div>
  );
};

/**
 * A progress bar built from dither cells. With a `value` the fill grows to
 * it, densest at its leading edge and capped with a solid cell; without
 * one a dithered comet sweeps the track. `parts` stacks several values,
 * each in its own colour, with a legend. `segments` cuts the bar into
 * blocks for step meters.
 */
export const ProgressBar = ({
  label,
  value,
  parts,
  unit = "",
  max = 100,
  valueText,
  hideLabel = false,
  fill = "gradient",
  color = "ink",
  bloom = "off",
  segments,
  animate = true,
  cell,
  className,
  ...props
}: ProgressBarProps) => {
  const labelId = useId();
  const limit = Math.max(max, 1e-9);
  const stacked = parts === undefined ? null : stackParts({ max: limit, parts });
  const total =
    parts === undefined
      ? (value ?? 0)
      : parts.reduce((sum, part) => sum + Math.max(0, part.value), 0);
  const determinate = stacked !== null || typeof value === "number";
  const ratio = determinate ? clamp01(total / limit) : null;
  const readout = valueText ?? `${Math.round((ratio ?? 0) * 100)}%`;
  const length = cellLength(cell);

  return (
    <div
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- the bar is drawn in dither cells, which a native progress element cannot hold
      role="progressbar"
      aria-labelledby={labelId}
      {...ariaValues({
        current: Math.min(max, Math.max(0, total)),
        determinate,
        max,
        readout,
        valueText,
      })}
      className={cn("flex w-full flex-col gap-2", className)}
      {...props}
    >
      <div
        className={cn(
          textVariants({ size: "sm" }),
          "flex items-baseline justify-between gap-4",
          hideLabel && "sr-only",
        )}
      >
        <span id={labelId} className={cn(textVariants({ variant: "body" }), "min-w-0 truncate")}>
          {label}
        </span>
        {determinate || valueText ? (
          <span
            aria-hidden="true"
            className={cn(textVariants({ variant: "caption" }), "shrink-0 tabular-nums")}
          >
            {readout}
          </span>
        ) : null}
      </div>
      <Track
        ratio={ratio}
        parts={stacked}
        fill={fill}
        color={color}
        bloom={bloom}
        segments={segments}
        animate={animate}
        cell={length}
        cellPx={cell}
      />
      {stacked === null ? null : (
        <PartsLegend parts={stacked} formatValue={(part) => `${number.format(part)}${unit}`} />
      )}
    </div>
  );
};
