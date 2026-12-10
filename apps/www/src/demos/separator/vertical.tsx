import { Separator } from "@haku/ui/components/separator";
import { Text } from "@haku/ui/components/text";

export function SeparatorVertical() {
  return (
    <div className="flex h-8 items-center gap-4">
      <Text size="sm">Domains</Text>
      <Separator orientation="vertical" />
      <Text size="sm">Mail accounts</Text>
    </div>
  );
}
