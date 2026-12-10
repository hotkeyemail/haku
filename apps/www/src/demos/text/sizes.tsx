import { Text } from "@haku/ui/components/text";

export function TextSizes() {
  return (
    <div className="flex flex-col items-start gap-3">
      {(["xs", "sm", "md", "lg", "xl"] as const).map((size) => (
        <Text key={size} size={size}>
          {size}: Haku checks DNS every five minutes
        </Text>
      ))}
    </div>
  );
}
