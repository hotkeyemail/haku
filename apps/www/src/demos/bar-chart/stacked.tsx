import { BarChart } from "@haku/ui/components/bar-chart";

const series = [
  { key: "delivered", label: "Delivered", color: "var(--success)" },
  { key: "deferred", label: "Deferred", color: "var(--warning)" },
  { key: "bounced", label: "Bounced", color: "var(--destructive)" },
];

const hours = Array.from({ length: 24 }, (_, hour) => {
  const total = 30 + ((hour * 37) % 50);
  const bounced = hour % 6 === 0 ? 2 : 0;
  const deferred = Math.round(total * 0.04);
  return {
    label: `${String(hour).padStart(2, "0")}h`,
    values: { delivered: total - bounced - deferred, deferred, bounced },
  };
});

export function BarChartStacked() {
  return (
    <div className="w-full">
      <BarChart label="Mail volume per hour, last 24 hours" series={series} data={hours} />
    </div>
  );
}
