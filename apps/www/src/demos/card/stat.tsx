import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@haku/ui/components/card";
import { ProgressBar } from "@haku/ui/components/progress-bar";
import { Text } from "@haku/ui/components/text";

export function CardStat() {
  return (
    <div className="grid w-full gap-4 sm:grid-cols-2">
      <Card>
        <CardHeader>
          <CardTitle>Received today</CardTitle>
          <CardDescription>+12% on yesterday</CardDescription>
        </CardHeader>
        <CardContent>
          <Text variant="stat">1,284</Text>
        </CardContent>
      </Card>
      <Card className="gap-2 px-4 py-4">
        <Text variant="caption">Storage</Text>
        <Text variant="stat">1.4 GB</Text>
        <ProgressBar
          label="Storage used"
          hideLabel
          value={1.4}
          max={10}
          valueText="1.4 of 10 GB"
          color="var(--foreground)"
        />
      </Card>
    </div>
  );
}
