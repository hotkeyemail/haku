import { useState } from "react";
import {
  ContextMenu,
  ContextMenuCheckboxItem,
  ContextMenuContent,
  ContextMenuLabel,
  ContextMenuTrigger,
} from "@haku/ui/components/context-menu";
import { Text } from "@haku/ui/components/text";

export function ContextMenuCheckbox() {
  const [wrap, setWrap] = useState(true);
  return (
    <ContextMenu>
      <ContextMenuTrigger className="flex h-24 w-64 items-center justify-center border">
        <Text variant="muted">Right-click here</Text>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuLabel>View</ContextMenuLabel>
        <ContextMenuCheckboxItem checked={wrap} onCheckedChange={setWrap}>
          Wrap lines
        </ContextMenuCheckboxItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
