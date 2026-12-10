import { Button } from "@haku/ui/components/button";
import { RiFileCopyLine, RiRefreshLine } from "@remixicon/react";

export function ButtonSizes() {
  return (
    <>
      <Button size="sm">Small</Button>
      <Button>Default</Button>
      <Button size="lg">Large</Button>
      <Button variant="outline" size="icon-sm" aria-label="Refresh">
        <RiRefreshLine />
      </Button>
      <Button variant="outline" size="icon" aria-label="Copy">
        <RiFileCopyLine />
      </Button>
    </>
  );
}
