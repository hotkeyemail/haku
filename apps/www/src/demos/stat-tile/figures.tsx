import { StatTile } from "../../examples/stat-tile";
import { accounts, received14 } from "../../examples/demo-data";

export function StatTileFigures() {
  return (
    <div className="grid w-full gap-4 sm:grid-cols-3">
      <StatTile
        label="Received today"
        value="1,284"
        delta={12}
        deltaLabel="on yesterday"
        trend={received14}
        trendLabel="Mail received per day, last 14 days"
      />
      <StatTile
        label="Bounce rate"
        value="1.2%"
        delta={-8}
        deltaGood="down"
        deltaLabel="on last week"
      />
      <StatTile
        label="Mail accounts"
        value={accounts.length}
        description="1 never signed in"
        descriptionTone="warning"
      />
    </div>
  );
}
