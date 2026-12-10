import { Text } from "@haku/ui/components/text";

export function TextVariants() {
  return (
    <div className="flex flex-col items-start gap-3">
      <Text variant="heading" level={3}>
        Heading: a title in sentence case
      </Text>
      <Text variant="kicker" level={3}>
        Kicker: a section heading
      </Text>
      <Text variant="body">Body: running text in the default colour.</Text>
      <Text variant="muted">Muted: secondary running text.</Text>
      <Text variant="label">Label: the name of a field or a value</Text>
      <Text variant="caption">Caption: small print next to something else</Text>
      <Text variant="code">bun run dev</Text>
      <Text variant="stat">1,284</Text>
    </div>
  );
}
