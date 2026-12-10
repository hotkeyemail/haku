import { ProgressBar } from "@haku/ui/components/progress-bar";

export function ProgressSegments() {
  return (
    <ProgressBar
      className="w-full"
      label="Setup steps"
      value={3}
      max={5}
      segments={5}
      color="var(--success)"
      valueText="3 of 5"
    />
  );
}
