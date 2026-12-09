"use client";

import { Switch as SwitchPrimitive } from "@base-ui/react/switch";
import { cn } from "cn";
import { textVariants } from "./text";

/**
 * ASCII switch: [OFF] or [ ON], the state written out. The on state is filled inside the
 * brackets. The accessible name comes from the label or `aria-label`, not the text.
 */
function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        textVariants({ size: "xs" }),
        "group/switch inline-flex select-none h-7 shrink-0 items-center uppercase outline-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring aria-invalid:fg-destructive data-disabled:cursor-not-allowed data-disabled:opacity-50",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          textVariants({ tone: "muted" }),
          "opacity-60 transition-colors group-hover/switch:fg-foreground motion-reduce:transition-none group-data-checked/switch:fg-foreground",
        )}
      >
        [
      </span>
      <span
        aria-hidden
        className={cn(
          textVariants({ tone: "muted" }),
          "inline-block w-3ch bg-transparent px-1 box-content text-center transition-colors motion-reduce:transition-none group-data-checked/switch:bg-primary group-data-checked/switch:fg-primary-foreground",
        )}
      >
        <span className="group-data-checked/switch:hidden">Off</span>
        <span className="hidden group-data-checked/switch:inline">On</span>
      </span>
      <span
        aria-hidden
        className={cn(
          textVariants({ tone: "muted" }),
          "opacity-60 transition-colors group-hover/switch:fg-foreground motion-reduce:transition-none group-data-checked/switch:fg-foreground",
        )}
      >
        ]
      </span>
      <SwitchPrimitive.Thumb data-slot="switch-thumb" className="hidden" />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
