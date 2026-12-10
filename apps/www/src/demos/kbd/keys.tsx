import { Kbd, KbdGroup } from "@haku/ui/components/kbd";

export function KbdKeys() {
  return (
    <>
      <KbdGroup>
        <Kbd>⌘</Kbd>
        <Kbd>K</Kbd>
      </KbdGroup>
      <Kbd>↑ ↓</Kbd>
      <Kbd>enter</Kbd>
      <Kbd>esc</Kbd>
    </>
  );
}
