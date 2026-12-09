"use client";

import { useId } from "react";
import type { ComponentProps } from "react";
import { Bar, BarChart as RechartsBarChart, CartesianGrid, XAxis, YAxis } from "recharts";
import type { BarShapeProps } from "recharts";

import { cssColor, seriesColor, usePrefersReducedMotion } from "@haku/ui/lib/dither";
import type { DitherColor, FillVariant } from "@haku/ui/lib/dither";
import {
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
} from "@haku/ui/components/chart";
import type { ChartConfig } from "@haku/ui/components/chart";
import { DITHER_TILES } from "@haku/ui/lib/dither-tiles";
import { cn } from "@haku/ui/lib/utils";

/** One stack in a bar: what it is called and how it is coloured. */
export interface BarChartSeries {
  /** Key into each datum's `values`. */
  key: string;
  /** Name in the legend, the tooltip and for screen readers. */
  label: string;
  /** A palette name or any CSS colour, such as `var(--success)`. Default: the next palette colour. */
  color?: DitherColor;
}

/** One bar: its axis label and a value for each series. */
export interface BarChartDatum {
  /** Under the bar and in its tooltip, such as `Mon` or `14:00`. */
  label: string;
  /** Value by series key. A missing key counts as 0. */
  values: Readonly<Record<string, number>>;
}

export interface BarChartProps extends Omit<ComponentProps<"figure">, "children"> {
  /** What the chart shows, such as "Mail volume, last 7 days". Starts the accessible summary. */
  label: string;
  /** The bars, left to right. */
  data: readonly BarChartDatum[];
  /** The stacks. One series draws plain bars; several stack from the bottom up, first at the bottom. */
  series: readonly BarChartSeries[];
  /** Height of the plot in px. Default 160. The width follows the element. */
  height?: number;
  /** Texture of the bars. Default `gradient` (dense dither), `dotted` is sparser, `solid` is flat. */
  fill?: FillVariant;
  /** Dither cell in CSS pixels. Default 2. Whole pixels stay crisp at any pixel ratio. */
  cell?: number;
  /** Show every n-th axis label. Default: enough to keep about eight on the axis. */
  labelEvery?: number;
  /** The legend under the plot. Default: shown when there is more than one series. */
  legend?: boolean;
  /** Grow from the baseline on mount. Default true; off under reduced motion. */
  animate?: boolean;
  /** Formats the axis. The tooltip and summary always show whole numbers. Default compact (1.2K). */
  format?: Intl.NumberFormatOptions;
}

const COMPACT: Intl.NumberFormatOptions = { maximumFractionDigits: 1, notation: "compact" };
const FULL = new Intl.NumberFormat("en", { maximumFractionDigits: 1 });

const niceTicks = (peak: number) => {
  const raw = peak / 4;
  const power = 10 ** Math.floor(Math.log10(raw > 0 ? raw : 1));
  const unit = (raw > 0 ? raw : 1) / power;
  const step = ([1, 2, 2.5, 5, 10].find((c) => c >= unit - 1e-9) ?? 10) * power;
  return Array.from({ length: 5 }, (_, index) => index * step);
};

/** A segment of a stack: a dither-patterned block with a solid cell-high cap on top. */
const Segment = ({
  x,
  y,
  width,
  height,
  pattern,
  color,
  cell,
  gap,
}: BarShapeProps & { pattern: string; color: string; cell: number; gap: boolean }) => {
  if (!(height > 0) || !(width > 0)) {
    return null;
  }
  // Rounding to whole pixels keeps pattern cells crisp.
  const top = Math.round(y);
  const bottom = Math.round(y + height);
  const left = Math.round(x);
  const w = Math.max(1, Math.round(width));
  const h = Math.max(cell, bottom - top - (gap ? 1 : 0));
  return (
    <g shapeRendering="crispEdges">
      <rect x={left} y={top} width={w} height={h} fill={pattern} />
      <rect x={left} y={top} width={w} height={cell} fill={color} />
    </g>
  );
};

/**
 * Bars of dither cells over time, such as mail per hour, built on the shadcn chart (Recharts).
 * Give one series for plain bars or several to stack them, each in its own colour (use theme
 * tokens such as `var(--success)`). Hover a bar to read its values; focus the plot and use the
 * arrow keys to move between bars. Patterns take their colours from CSS variables, so they follow
 * the theme with no script.
 */
export const BarChart = ({
  label,
  data,
  series,
  height = 160,
  fill = "gradient",
  cell = 2,
  labelEvery,
  legend,
  animate = true,
  format = COMPACT,
  className,
  ...props
}: BarChartProps) => {
  const id = useId().replace(/:/g, "");
  const reduced = usePrefersReducedMotion();
  const stacked = series.length > 1;
  const showLegend = legend ?? stacked;
  const axis = new Intl.NumberFormat("en", format);

  const config: ChartConfig = {};
  const resolved = series.map((s, index) => {
    config[s.key] = { color: cssColor(seriesColor(s.color, index)), label: s.label };
    return s;
  });

  const rows: Record<string, number | string>[] = data.map((d) => ({
    label: d.label,
    ...Object.fromEntries(resolved.map((s) => [s.key, Math.max(0, d.values[s.key] ?? 0)])),
  }));
  const totals = data.map((d) =>
    resolved.reduce((sum, s) => sum + Math.max(0, d.values[s.key] ?? 0), 0),
  );
  const peak = Math.max(0, ...totals);
  const ticks = niceTicks(peak);
  const peakIndex = totals.indexOf(peak);
  const summary =
    peak === 0 || peakIndex < 0
      ? `${label}: no data`
      : `${label}: ${rows.length} bars, total ${FULL.format(totals.reduce((a, b) => a + b, 0))}, peak ${FULL.format(peak)} at ${rows[peakIndex]?.label}`;
  const every = Math.max(1, labelEvery ?? Math.ceil(rows.length / 8));
  const tile = fill === "solid" ? null : DITHER_TILES[fill];
  const size = cell * 4;
  const patternId = (key: string) => `${id}-${key}`;

  return (
    <figure
      data-slot="bar-chart"
      aria-label={summary}
      className={cn("flex w-full flex-col", className)}
      {...props}
    >
      <ChartContainer config={config} className="aspect-auto w-full" style={{ height }}>
        <RechartsBarChart
          accessibilityLayer
          data={rows}
          margin={{ top: 4, right: 0, bottom: 0, left: 0 }}
          barCategoryGap="12%"
        >
          <defs>
            {tile
              ? resolved.map((s) => (
                  <pattern
                    key={s.key}
                    id={patternId(s.key)}
                    width={size}
                    height={size}
                    patternUnits="userSpaceOnUse"
                  >
                    {tile.map(([cx, cy]) => (
                      <rect
                        key={`${cx}${cy}`}
                        x={cx * cell}
                        y={cy * cell}
                        width={cell}
                        height={cell}
                        style={{ fill: `var(--color-${s.key})` }}
                      />
                    ))}
                  </pattern>
                ))
              : null}
          </defs>
          <CartesianGrid vertical={false} strokeDasharray="2 3" />
          <XAxis
            dataKey="label"
            tickLine={false}
            axisLine={{ className: "stroke-input" }}
            tickMargin={6}
            interval={every - 1}
          />
          <YAxis
            width={40}
            tickLine={false}
            axisLine={false}
            ticks={ticks}
            domain={[0, ticks.at(-1) ?? 1]}
            tickFormatter={(value: number) => axis.format(value)}
          />
          <ChartTooltip
            cursor={{ className: "fill-muted/60" }}
            content={<ChartTooltipContent showTotal={stacked} />}
          />
          {showLegend ? (
            <ChartLegend itemSorter={null} content={<ChartLegendContent className="pl-10" />} />
          ) : null}
          {resolved.map((s) => {
            const color = `var(--color-${s.key})`;
            return (
              <Bar
                key={s.key}
                dataKey={s.key}
                stackId="stack"
                fill={tile ? `url(#${patternId(s.key)})` : color}
                isAnimationActive={animate && !reduced}
                animationDuration={240}
                animationEasing="ease-out"
                shape={(shape: BarShapeProps) => (
                  <Segment
                    {...shape}
                    pattern={tile ? `url(#${patternId(s.key)})` : color}
                    color={color}
                    cell={cell}
                    gap={stacked}
                  />
                )}
              />
            );
          })}
        </RechartsBarChart>
      </ChartContainer>
    </figure>
  );
};
