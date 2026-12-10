import { ProgressBar } from "@haku/ui/components/progress-bar";

export function ProgressValues() {
  return (
    <div className="flex w-full flex-col gap-6">
      <ProgressBar label="Storage" value={14} color="var(--foreground)" valueText="1.4 of 10 GB" />
      <ProgressBar label="Setup" value={60} color="var(--success)" />
      <ProgressBar label="Bounce rate" value={82} color="var(--destructive)" />
    </div>
  );
}
