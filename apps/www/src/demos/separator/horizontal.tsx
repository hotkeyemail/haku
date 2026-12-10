import { Separator } from "@haku/ui/components/separator";
import { Text } from "@haku/ui/components/text";

export function SeparatorHorizontal() {
  return (
    <div className="flex w-full max-w-sm flex-col gap-4">
      <Text>Instance main</Text>
      <Separator />
      <Text tone="muted">Danger zone</Text>
    </div>
  );
}
