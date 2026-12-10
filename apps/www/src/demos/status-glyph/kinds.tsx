import { StatusGlyph } from "@haku/ui/components/status-glyph";
import { Text } from "@haku/ui/components/text";

export function StatusGlyphKinds() {
  return (
    <>
      {(["success", "error", "warning", "info", "neutral", "loading"] as const).map((kind) => (
        <Text key={kind} render={<span className="flex items-center gap-2" />} size="sm">
          <StatusGlyph kind={kind} />
          {kind}
        </Text>
      ))}
    </>
  );
}
