import { ProgressBar } from "@haku/ui/components/progress-bar";

import { StatTile } from "../../examples/stat-tile";

export function StatTileKicker() {
  return (
    <div className="grid w-full gap-4 sm:grid-cols-3">
      <StatTile label="Storage" kicker value="1.4 GB">
        <ProgressBar label="Storage used" hideLabel value={14} color="var(--foreground)" />
      </StatTile>
      <StatTile label="Deferred" value="38" delta={0} deltaLabel="on yesterday" />
      <StatTile label="Loading" value="0" loading />
    </div>
  );
}
