import {
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
} from "@haku/ui/components/chart";
import type { ChartConfig } from "@haku/ui/components/chart";
import { CartesianGrid, Line, LineChart, XAxis } from "recharts";

const config = {
  received: { label: "Received", color: "var(--foreground)" },
  delivered: { label: "Delivered", color: "var(--success)" },
} satisfies ChartConfig;

const days = [
  { day: "Mon", received: 812, delivered: 790 },
  { day: "Tue", received: 940, delivered: 905 },
  { day: "Wed", received: 880, delivered: 850 },
  { day: "Thu", received: 1020, delivered: 985 },
  { day: "Fri", received: 760, delivered: 730 },
  { day: "Sat", received: 410, delivered: 395 },
  { day: "Sun", received: 380, delivered: 365 },
];

export function ChartLine() {
  return (
    <ChartContainer config={config} className="w-full">
      <LineChart data={days} accessibilityLayer>
        <CartesianGrid vertical={false} />
        <XAxis dataKey="day" tickLine={false} axisLine={false} tickMargin={8} />
        <ChartTooltip content={<ChartTooltipContent />} />
        <ChartLegend content={<ChartLegendContent />} />
        <Line dataKey="received" type="monotone" stroke="var(--color-received)" dot={false} />
        <Line dataKey="delivered" type="monotone" stroke="var(--color-delivered)" dot={false} />
      </LineChart>
    </ChartContainer>
  );
}
