import { Checkbox } from "@haku/ui/components/checkbox";
import { Text } from "@haku/ui/components/text";

export function CheckboxStates() {
  return (
    <>
      <label htmlFor="cb-dmarc" className="flex items-center gap-3">
        <Checkbox id="cb-dmarc" defaultChecked /> Send DMARC reports
      </label>
      <label htmlFor="cb-catch" className="flex items-center gap-3">
        <Checkbox id="cb-catch" /> Catch-all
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
