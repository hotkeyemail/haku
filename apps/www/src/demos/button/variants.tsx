import { Button } from "@haku/ui/components/button";
import { RiAddLine, RiDeleteBinLine } from "@remixicon/react";

export function ButtonVariants() {
  return (
    <>
      <Button>
        <RiAddLine data-icon="inline-start" />
        Add domain
      </Button>
      <Button variant="outline">Check now</Button>
      <Button variant="destructive">
        <RiDeleteBinLine data-icon="inline-start" />
        Remove
      </Button>
      <Button variant="link">Link</Button>
    </>
  );
}
