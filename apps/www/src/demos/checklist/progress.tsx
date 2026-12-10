import { Checklist, ChecklistItem } from "@haku/ui/components/checklist";
import { ProgressBar } from "@haku/ui/components/progress-bar";

export function ChecklistProgress() {
  return (
    <div className="grid w-full gap-8 sm:grid-cols-2">
      <Checklist>
        <ChecklistItem done>Create an instance</ChecklistItem>
        <ChecklistItem done>Add a domain</ChecklistItem>
        <ChecklistItem>Publish the DNS records</ChecklistItem>
      </Checklist>
      <div className="flex flex-col justify-center gap-4">
        <ProgressBar
          label="Setup"
          value={3}
          max={5}
          segments={5}
          valueText="3 of 5"
          color="var(--success)"
        />
      </div>
    </div>
  );
}
