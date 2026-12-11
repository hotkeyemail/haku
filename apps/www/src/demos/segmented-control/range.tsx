import { SegmentedControl } from "@haku/ui/components/segmented-control";

export function SegmentedRange() {
  return (
    <div className="flex flex-wrap items-center gap-8">
      <SegmentedControl
        aria-label="Time range"
        defaultValue="7d"
        options={[
          { value: "24h", label: "24h" },
          { value: "7d", label: "7d" },
          { value: "30d", label: "30d" },
        ]}
      />
      <SegmentedControl
        aria-label="Sort by"
        defaultValue="new"
        options={[
          { value: "new", label: "Newest" },
          { value: "old", label: "Oldest" },
          { value: "big", label: "Largest", disabled: true },
        ]}
      />
    </div>
  );
}
