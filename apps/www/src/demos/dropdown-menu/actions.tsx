import { Button } from "@haku/ui/components/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@haku/ui/components/dropdown-menu";
import { RiDeleteBinLine, RiFileCopyLine, RiMore2Line, RiRefreshLine } from "@remixicon/react";

export function DropdownMenuActions() {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="outline" size="icon" aria-label="More" />}>
        <RiMore2Line />
      </DropdownMenuTrigger>
      <DropdownMenuContent>
        <DropdownMenuItem>
          <RiFileCopyLine /> Copy value
        </DropdownMenuItem>
        <DropdownMenuItem>
          <RiRefreshLine /> Check again
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem variant="destructive">
          <RiDeleteBinLine /> Remove
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
