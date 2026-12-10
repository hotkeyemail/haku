import { Spinner } from "@haku/ui/components/spinner";
import { Text } from "@haku/ui/components/text";

export function SpinnerBasic() {
  return (
    <>
      <Spinner />
      <Text render={<span className="flex items-center gap-2" />} size="sm" tone="warning">
        <Spinner /> Checking DKIM…
      </Text>
    </>
  );
}
