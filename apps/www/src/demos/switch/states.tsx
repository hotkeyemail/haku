import { Switch } from "@haku/ui/components/switch";
import { Text } from "@haku/ui/components/text";

export function SwitchStates() {
  return (
    <>
      <Switch defaultChecked aria-label="Sign-in alerts" />
      <Switch aria-label="Catch-all address" />
      <Switch disabled aria-label="Managed by the instance" />
      <Text size="sm" tone="muted">
        Each switch takes effect as soon as it is set.
      </Text>
    </>
  );
}
