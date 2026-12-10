import { Divider } from "@haku/ui/components/divider";

export function DividerHorizontal() {
  return (
    <div className="flex w-full flex-col gap-6">
      <Divider color="var(--foreground)" strength={0.4} />
      <Divider color="var(--success)" strength={0.5} />
    </div>
  );
}
