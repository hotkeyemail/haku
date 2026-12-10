import { Divider } from "@haku/ui/components/divider";

export function DividerLabel() {
  return (
    <div className="w-full">
      <Divider label="or" color="var(--foreground)" strength={0.4} />
    </div>
  );
}
