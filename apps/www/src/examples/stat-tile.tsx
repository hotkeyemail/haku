import { Text } from "@haku/ui/components/text";
import type { ComponentProps, ReactNode } from "react";

import { cn } from "@haku/ui/lib/utils";
import type { DitherColor } from "@haku/ui/lib/dither";
import { Card } from "@haku/ui/components/card";
import { Skeleton } from "@haku/ui/components/skeleton";
import { Sparkline } from "@haku/ui/components/sparkline";

type Tone = "default" | "success" | "warning" | "destructive" | "info";

export interface StatTileProps extends Omit<ComponentProps<"div">, "children"> {
  /** What the figure counts, such as "Received today". Sentence case. */
  label: string;
  /** Write the label as a section heading (uppercase) instead. Default false. */
  kicker?: boolean;
  /** The big figure, already formatted. */
  value: ReactNode;
  /** Change since the last period, in percent. Shown with its sign: `12` is `+12%`. */
  delta?: number;
  /** What the change is against, such as "on yesterday". */
  deltaLabel?: string;
  /**
   * Which direction is good news: `up` (default) colours a rise green and a fall red, `down` the
   * reverse (for bounces), `none` leaves the change neutral.
   */
  deltaGood?: "up" | "down" | "none";
  /** Values for a trend line under the figure, oldest first. */
  trend?: readonly number[];
  /** Accessible summary of the trend, such as "Mail received per hour, last 24 hours". Required with `trend`. */
  trendLabel?: string;
  /** Colour of the trend line. Default: the foreground. */
  trendColor?: DitherColor;
  /** A line of small print under the figure, such as "1 never signed in". */
  description?: ReactNode;
  /** Colour of the description. Default muted. */
  descriptionTone?: Tone;
  /** Show skeletons in place of the content, keeping the tile's size. */
  loading?: boolean;
  /** Extra content under the figure, such as a `ProgressBar`. */
  children?: ReactNode;
}

const deltaTone = (delta: number, good: "up" | "down" | "none"): Tone | "muted" => {
  if (delta === 0 || good === "none") {
    return "muted";
  }
  return delta > 0 === (good === "up") ? "success" : "destructive";
};

const formatDelta = (delta: number) => {
  const sign = delta > 0 ? "+" : delta < 0 ? "-" : "";
  return `${sign}${Math.abs(delta).toLocaleString("en", { maximumFractionDigits: 1 })}%`;
};

/**
 * One headline figure for an overview: a label, a big value, an optional change with its sign and
 * a good-or-bad colour, an optional trend line and small print. Built on `Card`; `loading` swaps
 * the content for skeletons of the same size.
 */
export const StatTile = ({
  label,
  kicker = false,
  value,
  delta,
  deltaLabel,
  deltaGood = "up",
  trend,
  trendLabel,
  trendColor = "var(--foreground)",
  description,
  descriptionTone = "default",
  loading = false,
  className,
  children,
  ...props
}: StatTileProps) => {
  if (loading) {
    return (
      <Card
        data-slot="stat-tile"
        aria-busy="true"
        className={cn("gap-3 px-4 py-4", className)}
        {...props}
      >
        <Skeleton shape="text" lines={1} className="w-24" />
        <Skeleton className="h-8 w-28" />
        <Skeleton className="h-4 w-full" />
      </Card>
    );
  }
  return (
    <Card data-slot="stat-tile" className={cn("gap-2 px-4 py-4", className)} {...props}>
      {kicker ? (
        <Text variant="kicker" level={3} tone="muted">
          {label}
        </Text>
      ) : (
        <Text variant="caption">{label}</Text>
      )}
      <Text variant="stat">{value}</Text>
      {trend !== undefined && trendLabel !== undefined ? (
        <Sparkline data={trend} label={trendLabel} color={trendColor} height={32} />
      ) : null}
      {children}
      {delta === undefined ? null : (
        <Text variant="caption" className="flex flex-wrap gap-x-1.5">
          <Text variant="caption" tone={deltaTone(delta, deltaGood)} className="tabular-nums">
            {formatDelta(delta)}
          </Text>
          {deltaLabel}
        </Text>
      )}
      {description === undefined ? null : (
        <Text variant="caption" tone={descriptionTone}>
          {description}
        </Text>
      )}
    </Card>
  );
};
