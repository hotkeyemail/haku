import { Button } from "@haku/ui/components/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@haku/ui/components/tooltip";
import { RiFileCopyLine } from "@remixicon/react";

export function TooltipIconButton() {
  return (
    <Tooltip>
      <TooltipTrigger render={<Button variant="outline" size="icon" aria-label="Copy" />}>
        <RiFileCopyLine />
      </TooltipTrigger>
      <TooltipContent>Copy value</TooltipContent>
    </Tooltip>
  );
}
