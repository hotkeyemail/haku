import { Sparkline } from "@haku/ui/components/sparkline";

const received = [812, 940, 880, 1020, 760, 410, 380, 905, 1100, 1042, 988, 1210, 1150, 1284];

export function SparklineColours() {
  return (
    <div className="grid w-full gap-6 sm:grid-cols-3">
      <Sparkline data={received} label="Delivered" color="var(--success)" height={32} />
      <Sparkline
        data={[...received].reverse()}
        label="Bounced"
        color="var(--destructive)"
        height={32}
      />
      <Sparkline
        data={received}
        label="Line only"
        color="var(--foreground)"
        height={32}
        area={false}
      />
    </div>
  );
}
