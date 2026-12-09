import { Checkbox as CheckboxPrimitive } from "@base-ui/react/checkbox";
import { cn } from "cn";
import { textVariants } from "./text";

/**
 * ASCII checkbox: [ ] and [x], with [-] for a mixed state. It is an input, so it shows it: a
 * pointer cursor and brackets that light up on hover and focus. The mark sits in a fixed
 * one-character cell, so the glyphs never move between states. Checklist items are the
 * read-only counterpart and look different.
 */
function Checkbox({ className, ...props }: CheckboxPrimitive.Root.Props) {
  return (
    <CheckboxPrimitive.Root
      data-slot="checkbox"
      className={cn(
        textVariants({ size: "sm", tone: "muted" }),
        "group/checkbox peer relative inline-flex cursor-pointer shrink-0 items-center leading-none whitespace-nowrap transition-colors outline-none after:absolute after:-inset-x-3 after:-inset-y-2 hover:fg-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring motion-reduce:transition-none data-disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:fg-destructive data-checked:fg-foreground data-indeterminate:fg-foreground",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className="transition-colors group-focus-visible/checkbox:fg-foreground group-not-data-disabled/checkbox:group-hover/checkbox:fg-foreground motion-reduce:transition-none"
      >
        [
      </span>
      <span aria-hidden className="relative inline-block w-ch text-center">
        {/* An invisible x holds the cell open, so [ ] and [x] have the same box and baseline. */}
        <span className="invisible">x</span>
        <CheckboxPrimitive.Indicator
          data-slot="checkbox-indicator"
          className="absolute inset-0 text-center"
          render={(indicatorProps, state) => (
            <span {...indicatorProps}>{state.indeterminate ? "-" : "x"}</span>
          )}
        />
      </span>
      <span
        aria-hidden
        className="transition-colors group-focus-visible/checkbox:fg-foreground group-not-data-disabled/checkbox:group-hover/checkbox:fg-foreground motion-reduce:transition-none"
      >
        ]
      </span>
    </CheckboxPrimitive.Root>
  );
}

export { Checkbox };
