import { ScrollArea } from "@haku/ui/components/scroll-area";
import { Text } from "@haku/ui/components/text";

const lines = Array.from(
  { length: 20 },
  (_, i) => `${String(i + 1).padStart(2, "0")}  ${"mail ".repeat(24)}`,
);

export function ScrollBoth() {
  return (
    <ScrollArea
      aria-label="Wide content"
      orientation="both"
      className="h-32 w-full border border-border"
    >
      <Text render={<pre className="w-max px-4 py-3" />} size="xs">
        {lines.join("\n")}
      </Text>
    </ScrollArea>
  );
}
