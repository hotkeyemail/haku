import { Divider } from "@haku/ui/components/divider";
import { Text } from "@haku/ui/components/text";

export function DividerVertical() {
  return (
    <div className="flex h-20 w-full items-stretch gap-6">
      <Text render={<span className="self-center" />}>Domains</Text>
      <Divider orientation="vertical" color="var(--foreground)" strength={0.4} />
      <Text render={<span className="self-center" />}>Mail accounts</Text>
    </div>
  );
}
