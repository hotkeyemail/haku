import { ProgressBar } from "@haku/ui/components/progress-bar";

export function ProgressParts() {
  return (
    <ProgressBar
      className="w-full"
      label="Storage by kind"
      max={10}
      unit=" GB"
      parts={[
        { label: "Mail", value: 3, color: "var(--foreground)" },
        { label: "Attachments", value: 2, color: "var(--info)" },
        { label: "Trash", value: 1, color: "var(--warning)" },
      ]}
    />
  );
}
