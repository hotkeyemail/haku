import { ProgressBar } from "@haku/ui/components/progress-bar";

export function ProgressIndeterminate() {
  return <ProgressBar className="w-full" label="Checking DNS" color="var(--foreground)" />;
}
