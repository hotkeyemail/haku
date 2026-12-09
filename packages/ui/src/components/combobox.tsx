"use client";

import * as React from "react";
import { Combobox as ComboboxPrimitive } from "@base-ui/react/combobox";
import { RiArrowDownSLine, RiCheckLine, RiCloseLine } from "@remixicon/react";
import { cn } from "cn";
import { textVariants } from "./text";

import { InputGroup, InputGroupAddon, InputGroupInput } from "@haku/ui/components/input-group";

/**
 * A searchable select: type to filter the list, arrow keys to move, Enter to choose. Use `Select`
 * when the list is short enough to scan; use this when people would rather type.
 */
const AnchorContext = React.createContext<React.RefObject<HTMLDivElement | null> | null>(null);

function Combobox<Value, Multiple extends boolean | undefined = false>(
  props: ComboboxPrimitive.Root.Props<Value, Multiple>,
) {
  // The list is anchored to the whole input group, so it is as wide as the field.
  const anchor = React.useRef<HTMLDivElement | null>(null);
  return (
    <AnchorContext.Provider value={anchor}>
      <ComboboxPrimitive.Root {...props} />
    </AnchorContext.Provider>
  );
}

function ComboboxValue({ ...props }: ComboboxPrimitive.Value.Props) {
  return <ComboboxPrimitive.Value data-slot="combobox-value" {...props} />;
}

const iconButton = cn(
  textVariants({ tone: "muted" }),
  "inline-flex size-6 shrink-0 cursor-pointer items-center justify-center outline-none hover:fg-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50 svg-inert svg-4",
);

function ComboboxTrigger({ className, children, ...props }: ComboboxPrimitive.Trigger.Props) {
  return (
    <ComboboxPrimitive.Trigger
      data-slot="combobox-trigger"
      className={cn(iconButton, className)}
      {...props}
    >
      {children ?? <RiArrowDownSLine />}
    </ComboboxPrimitive.Trigger>
  );
}

function ComboboxClear({ className, ...props }: ComboboxPrimitive.Clear.Props) {
  return (
    <ComboboxPrimitive.Clear
      data-slot="combobox-clear"
      aria-label="Clear"
      className={cn(iconButton, className)}
      {...props}
    >
      <RiCloseLine />
    </ComboboxPrimitive.Clear>
  );
}

function ComboboxInput({
  className,
  disabled = false,
  showTrigger = true,
  showClear = false,
  ...props
}: ComboboxPrimitive.Input.Props & {
  showTrigger?: boolean;
  showClear?: boolean;
}) {
  const anchor = React.useContext(AnchorContext);
  return (
    <InputGroup ref={anchor} className={cn("w-auto", className)}>
      <ComboboxPrimitive.Input render={<InputGroupInput disabled={disabled} />} {...props} />
      <InputGroupAddon align="inline-end" className="gap-0.5">
        {showClear && <ComboboxClear disabled={disabled} />}
        {showTrigger && <ComboboxTrigger disabled={disabled} aria-label="Show options" />}
      </InputGroupAddon>
    </InputGroup>
  );
}

function ComboboxContent({
  className,
  side = "bottom",
  sideOffset = 4,
  align = "start",
  alignOffset = 0,
  anchor,
  ...props
}: ComboboxPrimitive.Popup.Props &
  Pick<
    ComboboxPrimitive.Positioner.Props,
    "side" | "align" | "sideOffset" | "alignOffset" | "anchor"
  >) {
  const inherited = React.useContext(AnchorContext);
  return (
    <ComboboxPrimitive.Portal>
      <ComboboxPrimitive.Positioner
        side={side}
        sideOffset={sideOffset}
        align={align}
        alignOffset={alignOffset}
        anchor={anchor ?? inherited}
        className="isolate z-50"
      >
        <ComboboxPrimitive.Popup
          data-slot="combobox-content"
          className={cn(
            // The same fade and scale as Select.
            cn(
              textVariants({ tone: "foreground" }),
              "group/combobox-content relative max-h-available w-anchor max-w-available min-w-36 origin-popup overflow-hidden border border-input bg-popover transition duration-150 ease-out data-starting-style:scale-95 data-starting-style:opacity-0 data-ending-style:scale-95 data-ending-style:opacity-0 motion-reduce:transition-none",
            ),
            className,
          )}
          {...props}
        />
      </ComboboxPrimitive.Positioner>
    </ComboboxPrimitive.Portal>
  );
}

function ComboboxList({ className, ...props }: ComboboxPrimitive.List.Props) {
  return (
    <ComboboxPrimitive.List
      data-slot="combobox-list"
      className={cn(
        "max-h-list scroll-py-1 overflow-y-auto overscroll-contain data-empty:p-0",
        className,
      )}
      {...props}
    />
  );
}

/** An option: `›` while highlighted by the pointer or keyboard, a check while selected. */
function ComboboxItem({ className, children, ...props }: ComboboxPrimitive.Item.Props) {
  return (
    <ComboboxPrimitive.Item
      data-slot="combobox-item"
      className={cn(
        textVariants({ size: "xs" }),
        "group/combobox-item relative flex w-full cursor-default items-center gap-2 py-2 pr-8 pl-6 outline-hidden select-none data-highlighted:bg-accent data-highlighted:fg-accent-foreground data-disabled:pointer-events-none data-disabled:opacity-50 svg-inert svg-4",
        className,
      )}
      {...props}
    >
      <span
        aria-hidden
        className={cn(
          textVariants({ tone: "muted" }),
          "absolute left-3 hidden group-data-highlighted/combobox-item:inline",
        )}
      >
        ›
      </span>
      {children}
      <ComboboxPrimitive.ItemIndicator
        render={
          <span className="pointer-events-none absolute right-2.5 flex size-4 items-center justify-center" />
        }
      >
        <RiCheckLine className="pointer-events-none" />
      </ComboboxPrimitive.ItemIndicator>
    </ComboboxPrimitive.Item>
  );
}

function ComboboxGroup({ className, ...props }: ComboboxPrimitive.Group.Props) {
  return <ComboboxPrimitive.Group data-slot="combobox-group" className={className} {...props} />;
}

function ComboboxLabel({ className, ...props }: ComboboxPrimitive.GroupLabel.Props) {
  return (
    <ComboboxPrimitive.GroupLabel
      data-slot="combobox-label"
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "px-3 py-2 tracking-widest uppercase",
        className,
      )}
      {...props}
    />
  );
}

function ComboboxCollection({ ...props }: ComboboxPrimitive.Collection.Props) {
  return <ComboboxPrimitive.Collection data-slot="combobox-collection" {...props} />;
}

/** Shown in place of the list when nothing matches the text. */
function ComboboxEmpty({ className, ...props }: ComboboxPrimitive.Empty.Props) {
  return (
    <ComboboxPrimitive.Empty
      data-slot="combobox-empty"
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "hidden w-full px-3 py-3 group-data-empty/combobox-content:block",
        className,
      )}
      {...props}
    />
  );
}

function ComboboxSeparator({ className, ...props }: ComboboxPrimitive.Separator.Props) {
  return (
    <ComboboxPrimitive.Separator
      data-slot="combobox-separator"
      className={cn("h-px bg-border", className)}
      {...props}
    />
  );
}

export {
  Combobox,
  ComboboxClear,
  ComboboxCollection,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxGroup,
  ComboboxInput,
  ComboboxItem,
  ComboboxLabel,
  ComboboxList,
  ComboboxSeparator,
  ComboboxTrigger,
  ComboboxValue,
};
