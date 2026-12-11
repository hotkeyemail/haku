import { Text } from "@haku/ui/components/text";

export function TextTones() {
  return (
    <>
      {(["foreground", "muted", "success", "warning", "destructive", "info"] as const).map(
        (tone) => (
          <Text key={tone} tone={tone}>
            {tone}
          </Text>
        ),
      )}
    </>
  );
}
