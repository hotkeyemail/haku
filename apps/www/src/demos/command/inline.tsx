import {
  Command,
  CommandFooter,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandShortcut,
} from "@haku/ui/components/command";
import { Kbd } from "@haku/ui/components/kbd";
import { RiAddLine, RiGlobalLine, RiMailLine } from "@remixicon/react";

export function CommandInline() {
  return (
    <Command className="w-full max-w-lg border border-input">
      <CommandInput placeholder="Search or run a command" />
      <CommandList>
        <CommandGroup heading="Go to">
          <CommandItem>
            <RiGlobalLine />
            Domains
            <CommandShortcut>⌘1</CommandShortcut>
          </CommandItem>
          <CommandItem>
            <RiMailLine />
            Mail accounts
          </CommandItem>
        </CommandGroup>
        <CommandGroup heading="Actions">
          <CommandItem>
            <RiAddLine />
            Add domain
          </CommandItem>
        </CommandGroup>
      </CommandList>
      <CommandFooter>
        <span>
          <Kbd>↑ ↓</Kbd> move
        </span>
        <span>
          <Kbd>enter</Kbd> run
        </span>
      </CommandFooter>
    </Command>
  );
}
