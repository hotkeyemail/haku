import { Divider } from "@haku/ui/components/divider";

export function DividerVertical() {
  return (
    <div className="flex h-20 w-full items-stretch gap-6">
      <span className="self-center">Domains</span>
      <Divider orientation="vertical" color="var(--foreground)" strength={0.4} />
      <span className="self-center">Mail accounts</span>
    </div>
  );
}
