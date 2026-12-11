import { Logo } from "@haku/ui/components/logo";
import { Text } from "@haku/ui/components/text";

export function LogoSizes() {
  return (
    <>
      <Logo className="size-4" />
      <Logo className="size-6" />
      <Logo className="size-10" />
      <Text tone="info" render={<span className="inline-flex" />}>
        <Logo className="size-6" />
      </Text>
    </>
  );
}
