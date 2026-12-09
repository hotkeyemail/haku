// Derived from dithercn (MIT). See THIRD_PARTY_NOTICES.md.
"use client";

import { useId } from "react";
import type { ComponentProps } from "react";
import { Area, AreaChart, YAxis } from "recharts";

import { cssColor, usePrefersReducedMotion } from "@haku/ui/lib/dither";
import type { DitherColor, FillVariant } from "@haku/ui/lib/dither";
import { ChartContainer, ChartTooltip, ChartTooltipContent } from "@haku/ui/components/chart";
import type { ChartConfig } from "@haku/ui/components/chart";
import { DITHER_TILES } from "@haku/ui/lib/dither-tiles";
import { cn } from "@haku/ui/lib/utils";

export interface SparklineProps extends Omit<ComponentProps<"figure">, "children"> {
  /** Values in order, oldest first. */
  data: readonly number[];
  /** What the trend shows, such as "Revenue, last 30 days". Starts the accessible summary. */
  label: string;
  /** Height in px. Default 32. The width follows the element, so size it with `className`. */
  height?: number;
  /** Colour: a palette name (`"green"`) or any CSS colour. Default `ink`. */
  color?: DitherColor;
  /** Dithered fill under the line. Default true. */
  area?: boolean;
  /** Texture of the fill. Default `gradient` (dense dither), `dotted` is sparser, `solid` is flat. */
  fill?: FillVariant;
  /** Hover or arrow-key a point to read its value and label. Default false: a sparkline is a glance. */
  interactive?: boolean;
  /** Name of each point for the tooltip, such as `Mon`. Same order as `data`. */
  labels?: readonly string[];
  /** Entrance motion. Default true; always off under reduced motion. */
  animate?: boolean;
  /** Dot on the latest value. Default true. */
  dot?: boolean;
  /** Dither cell in px. Default 2. Whole pixels stay crisp at any pixel ratio. */
  cell?: number;
  /** The value range the height covers, as `[min, max]`. Default: the data's own range. */
  domain?: readonly [number, number];
  /** Formats values in the summary and the tooltip. Default compact (1.2K). */
  format?: Intl.NumberFormatOptions;
}

const COMPACT: Intl.NumberFormatOptions = { maximumFractionDigits: 1, notation: "compact" };

/** "Revenue: 1.2K to 3.4K, low 1K, high 3.6K". */
const describe = (label: string, data: readonly number[], numbers: Intl.NumberFormat) => {
  const [first] = data;
  const last = data.at(-1);
  if (first === undefined || last === undefined) {
    return `${label}: no data`;
  }
  return `${label}: ${numbers.format(first)} to ${numbers.format(last)}, low ${numbers.format(Math.min(...data))}, high ${numbers.format(Math.max(...data))}`;
};

/**
 * A tiny trend line for tables and stat cards, built on the shadcn chart (Recharts): a solid
 * 1px line, a dithered fill under it and a dot on the latest value. Colours come from CSS
 * variables, so it follows the theme. Its accessible name summarises the trend in words.
 */
export const Sparkline = ({
  data,
  label,
  height = 32,
  color = "ink",
  area = true,
  fill = "gradient",
  interactive = false,
  labels,
  animate = true,
  dot = true,
  cell = 2,
  domain,
  format = COMPACT,
  className,
  style,
  ...props
}: SparklineProps) => {
  const id = useId().replaceAll(":", "");
  const reduced = usePrefersReducedMotion();
  const numbers = new Intl.NumberFormat("en", format);
  const config: ChartConfig = { value: { color: cssColor(color), label } };
  const rows = data.map((value, index) => ({ label: labels?.[index] ?? String(index + 1), value }));
  const tile = fill === "solid" ? null : DITHER_TILES[fill];
  const size = cell * 4;
  const patternId = `${id}-fill`;
  const lineColor = "var(--color-value)";
  const range = domain ?? [Math.min(...data), Math.max(...data)];
  const last = rows.length - 1;

  return (
    <figure
      data-slot="sparkline"
      aria-label={describe(label, data, numbers)}
      className={cn("w-full", className)}
      style={{ height, ...style }}
      {...props}
    >
      <ChartContainer config={config} className="aspect-auto size-full">
        <AreaChart
          accessibilityLayer={interactive}
          data={rows}
          margin={{ top: 3, right: 3, bottom: 1, left: 3 }}
        >
          <defs>
            {tile ? (
              <pattern id={patternId} width={size} height={size} patternUnits="userSpaceOnUse">
                {tile.map(([cx, cy]) => (
                  <rect
                    key={`${cx}${cy}`}
                    x={cx * cell}
                    y={cy * cell}
                    width={cell}
                    height={cell}
                    style={{ fill: lineColor }}
                  />
                ))}
              </pattern>
            ) : null}
          </defs>
          <YAxis hide domain={[range[0], range[1]]} />
          {interactive ? (
            <ChartTooltip
              cursor={{ className: "stroke-border", strokeDasharray: "2 3" }}
              content={
                <ChartTooltipContent
                  hideIndicator
                  formatter={(value) => (
                    <span className="tabular-nums">{numbers.format(Number(value))}</span>
                  )}
                />
              }
            />
          ) : null}
          <Area
            dataKey="value"
            type="linear"
            stroke={lineColor}
            strokeWidth={1}
            fill={area ? (tile ? `url(#${patternId})` : lineColor) : "none"}
            fillOpacity={area && !tile ? 0.2 : 1}
            baseValue="dataMin"
            isAnimationActive={animate && !reduced}
            animationDuration={240}
            animationEasing="ease-out"
            dot={(shape) => {
              const { cx, cy, index } = shape as { cx?: number; cy?: number; index?: number };
              return dot && index === last && cx !== undefined && cy !== undefined ? (
                <circle
                  key="latest"
                  cx={cx}
                  cy={cy}
                  r={2.5}
                  fill={lineColor}
                  stroke="var(--dither-paper)"
                  strokeWidth={1.5}
                />
              ) : (
                <g key={`dot-${index}`} />
              );
            }}
            activeDot={
              interactive
                ? { r: 2.5, fill: lineColor, stroke: "var(--dither-paper)", strokeWidth: 1.5 }
                : false
            }
          />
        </AreaChart>
      </ChartContainer>
    </figure>
  );
};
