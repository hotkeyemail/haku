import { Checkbox } from "@haku/ui/components/checkbox";
import { Text } from "@haku/ui/components/text";

export function CheckboxStates() {
  return (
    <>
      <label htmlFor="cb-dmarc" className="flex items-center gap-3">
        <Checkbox id="cb-dmarc" defaultChecked />
        <Text render={<span />}>Send DMARC reports</Text>
      </label>
      <label htmlFor="cb-catch" className="flex items-center gap-3">
        <Checkbox id="cb-catch" />
        <Text render={<span />}>Catch-all</Text>
      </label>
      <label htmlFor="cb-off" className="flex items-center gap-3">
        <Checkbox id="cb-off" disabled />
        <Text render={<span />} size="sm" tone="muted">
          Disabled
        </Text>
      </label>
    </>
  );
}
