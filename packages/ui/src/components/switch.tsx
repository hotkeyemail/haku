"use client";

import { Switch as SwitchPrimitive } from "@base-ui/react/switch";
import { cn } from "cn";

/**
 * ASCII switch: [OFF] or [ ON], the state written out. The on state is filled inside the
 * brackets. The accessible name comes from the label or `aria-label`, not the text.
 */
function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        "group/switch inline-flex select-none h-7 shrink-0 items-center rounded-none text-xs uppercase outline-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring aria-invalid:text-destructive data-disabled:cursor-not-allowed data-disabled:opacity-50",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className="text-muted-foreground/60 transition-colors group-hover/switch:text-foreground motion-reduce:transition-none group-data-checked/switch:text-foreground"
      >
        [
      </span>
      <span
        aria-hidden
        className="inline-block w-[3ch] bg-transparent px-1 box-content text-center text-muted-foreground transition-colors motion-reduce:transition-none group-data-checked/switch:bg-primary group-data-checked/switch:text-primary-foreground"
      >
        <span className="group-data-checked/switch:hidden">Off</span>
        <span className="hidden group-data-checked/switch:inline">On</span>
      </span>
      <span
        aria-hidden
        className="text-muted-foreground/60 transition-colors group-hover/switch:text-foreground motion-reduce:transition-none group-data-checked/switch:text-foreground"
      >
        ]
      </span>
      <SwitchPrimitive.Thumb data-slot="switch-thumb" className="hidden" />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
