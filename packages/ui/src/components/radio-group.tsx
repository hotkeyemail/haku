"use client";

import { Radio as RadioPrimitive } from "@base-ui/react/radio";
import { RadioGroup as RadioGroupPrimitive } from "@base-ui/react/radio-group";
import { cn } from "cn";

/** One choice out of several. Label it with `aria-label`, or wrap it in a `FieldSet` with a legend. */
function RadioGroup({ className, ...props }: RadioGroupPrimitive.Props) {
  return (
    <RadioGroupPrimitive
      data-slot="radio-group"
      className={cn("grid w-full gap-2", className)}
      {...props}
    />
  );
}

/**
 * ASCII radio: ( ) and (•), the same affordances as Checkbox: a pointer cursor and parentheses
 * that light up on hover and focus. The mark sits in a fixed one-character cell. Put it in a `FieldLabel`
 * (or a `Label` with `htmlFor`) to name it.
 */
function RadioGroupItem({ className, ...props }: RadioPrimitive.Root.Props) {
  return (
    <RadioPrimitive.Root
      data-slot="radio-group-item"
      className={cn(
        "group/radio peer relative inline-flex cursor-pointer shrink-0 items-center rounded-none text-sm leading-none whitespace-nowrap text-muted-foreground transition-colors outline-none after:absolute after:-inset-x-3 after:-inset-y-2 hover:text-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring motion-reduce:transition-none data-checked:text-foreground data-disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:text-destructive",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className="transition-colors group-hover/radio:text-foreground group-focus-visible/radio:text-foreground group-data-disabled/radio:group-hover/radio:text-inherit motion-reduce:transition-none"
      >
        (
      </span>
      <span aria-hidden className="relative inline-block w-[1ch] text-center">
        {/* An invisible bullet holds the cell open, so ( ) and (•) have the same box and baseline. */}
        <span className="invisible">•</span>
        <RadioPrimitive.Indicator
          data-slot="radio-group-indicator"
          className="absolute inset-0 text-center"
          render={<span />}
        >
          •
        </RadioPrimitive.Indicator>
      </span>
      <span
        aria-hidden
        className="transition-colors group-hover/radio:text-foreground group-focus-visible/radio:text-foreground group-data-disabled/radio:group-hover/radio:text-inherit motion-reduce:transition-none"
      >
        )
      </span>
    </RadioPrimitive.Root>
  );
}

export { RadioGroup, RadioGroupItem };
