import { Sparkline } from "@haku/ui/components/sparkline";

const received = [812, 940, 880, 1020, 760, 410, 380, 905, 1100, 1042, 988, 1210, 1150, 1284];

export function SparklineInteractive() {
  return (
    <div className="w-full max-w-sm">
      <Sparkline
        data={received}
        label="Mail received per day, last 14 days"
        color="var(--foreground)"
        height={40}
        interactive
        labels={received.map((_, index) => `Day ${index + 1}`)}
      />
    </div>
  );
}
