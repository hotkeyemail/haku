import { BarChart } from "@haku/ui/components/bar-chart";

const series = [
  { key: "delivered", label: "Delivered", color: "var(--success)" },
  { key: "deferred", label: "Deferred", color: "var(--warning)" },
  { key: "bounced", label: "Bounced", color: "var(--destructive)" },
];

const days = [
  { label: "Mon", delivered: 790, deferred: 32, bounced: 10 },
  { label: "Tue", delivered: 905, deferred: 36, bounced: 11 },
  { label: "Wed", delivered: 850, deferred: 34, bounced: 9 },
  { label: "Thu", delivered: 985, deferred: 40, bounced: 12 },
  { label: "Fri", delivered: 730, deferred: 28, bounced: 8 },
  { label: "Sat", delivered: 395, deferred: 14, bounced: 4 },
  { label: "Sun", delivered: 365, deferred: 12, bounced: 3 },
];

const data = days.map(({ label, delivered, deferred, bounced }) => ({
  label,
  values: { delivered, deferred, bounced },
}));

export function BarChartTextures() {
  return (
    <div className="grid w-full gap-6 sm:grid-cols-2">
      <BarChart
        label="Mail volume, last 7 days (dotted)"
        series={series}
        data={data}
        fill="dotted"
        height={120}
      />
      <BarChart
        label="Mail volume, last 7 days (solid)"
        series={series}
        data={data}
        fill="solid"
        height={120}
      />
    </div>
  );
}
