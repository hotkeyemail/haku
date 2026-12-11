import { BarChart } from "@haku/ui/components/bar-chart";

const days = [
  { label: "Mon", received: 812 },
  { label: "Tue", received: 940 },
  { label: "Wed", received: 880 },
  { label: "Thu", received: 1020 },
  { label: "Fri", received: 760 },
  { label: "Sat", received: 410 },
  { label: "Sun", received: 380 },
];

export function BarChartSingleSeries() {
  return (
    <div className="w-full">
      <BarChart
        label="Mail received per day, last 7 days"
        series={[{ key: "received", label: "Received", color: "var(--foreground)" }]}
        data={days.map((day) => ({ label: day.label, values: { received: day.received } }))}
      />
    </div>
  );
}
