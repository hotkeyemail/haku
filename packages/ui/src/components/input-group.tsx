"use client";

import { textVariants } from "@haku/ui/components/text";

import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

import { Button } from "@haku/ui/components/button";
import { Input } from "@haku/ui/components/input";
import { Textarea } from "@haku/ui/components/textarea";

function InputGroup({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="input-group"
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- a fieldset would impose its own sizing and layout on the frame
      role="group"
      className={cn(
        "group/input-group input-group-frame relative flex h-9 w-full min-w-0 items-center border border-input bg-transparent transition-colors outline-none in-data-[slot=combobox-content]:focus-within:border-inherit has-[>textarea]:h-auto",
        className,
      )}
      {...props}
    />
  );
}

const inputGroupAddonVariants = cva(
  [
    textVariants({ size: "xs", tone: "muted" }),
    "flex h-auto cursor-text items-center justify-center gap-2 py-1.5 font-medium select-none group-data-disabled/input-group:opacity-50 svg-4",
  ],
  {
    variants: {
      align: {
        "inline-start": "order-first pl-2 has-[>button]:-ml-1 has-[>kbd]:-ml-0.5",
        "inline-end": "order-last pr-2 has-[>button]:-mr-1 has-[>kbd]:-mr-0.5",
        "block-start": "order-first w-full justify-start px-3 pt-2 [.border-b]:pb-2",
        "block-end": "order-last w-full justify-start px-3 pb-2 [.border-t]:pt-2",
      },
    },
    defaultVariants: {
      align: "inline-start",
    },
  },
);

/**
 * Clicking the padding of an addon focuses the field beside it. It is a pointer convenience only:
 * the field is already reachable with the keyboard, so the addon takes no role or key handler.
 */
function focusControl(event: MouseEvent) {
  const { target, currentTarget } = event;
  if (target instanceof Element && target.closest("button")) return;
  if (currentTarget instanceof Element)
    currentTarget.parentElement?.querySelector("input")?.focus();
}

function InputGroupAddon({
  className,
  align = "inline-start",
  ref,
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof inputGroupAddonVariants>) {
  const attach = React.useCallback(
    (element: HTMLDivElement | null) => {
      element?.addEventListener("click", focusControl);
      if (typeof ref === "function") ref(element);
      else if (ref) ref.current = element;
      return () => {
        element?.removeEventListener("click", focusControl);
        if (typeof ref === "function") ref(null);
        else if (ref) ref.current = null;
      };
    },
    [ref],
  );
  return (
    <div
      ref={attach}
      data-slot="input-group-addon"
      data-align={align}
      className={cn(inputGroupAddonVariants({ align }), className)}
      {...props}
    />
  );
}

const inputGroupButtonVariants = cva([textVariants({ size: "xs" }), "flex items-center gap-2"], {
  variants: {
    size: {
      xs: "h-6 gap-1 px-1.5 svg-3",
      sm: "gap-1",
      "icon-xs": "size-6 p-0 has-[>svg]:p-0",
      "icon-sm": "size-7 p-0 has-[>svg]:p-0",
    },
  },
  defaultVariants: {
    size: "xs",
  },
});

function InputGroupButton({
  className,
  type = "button",
  variant = "outline",
  size = "xs",
  ...props
}: Omit<React.ComponentProps<typeof Button>, "size" | "type"> &
  VariantProps<typeof inputGroupButtonVariants> & {
    type?: "button" | "submit" | "reset";
  }) {
  return (
    <Button
      type={type}
      data-size={size}
      variant={variant}
      className={cn(inputGroupButtonVariants({ size }), className)}
      {...props}
    />
  );
}

function InputGroupText({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "flex items-center gap-2 svg-inert svg-4",
        className,
      )}
      {...props}
    />
  );
}

function InputGroupInput({ className, ...props }: React.ComponentProps<"input">) {
  return (
    <Input
      data-slot="input-group-control"
      className={cn(
        "flex-1 border-0 bg-transparent ring-0 focus-visible:ring-0 disabled:bg-transparent aria-invalid:ring-0 dark:bg-transparent dark:disabled:bg-transparent",
        className,
      )}
      {...props}
    />
  );
}

function InputGroupTextarea({ className, ...props }: React.ComponentProps<"textarea">) {
  return (
    <Textarea
      data-slot="input-group-control"
      className={cn(
        "flex-1 resize-none border-0 bg-transparent py-2 ring-0 focus-visible:ring-0 disabled:bg-transparent aria-invalid:ring-0 dark:bg-transparent dark:disabled:bg-transparent",
        className,
      )}
      {...props}
    />
  );
}

export {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupText,
  InputGroupInput,
  InputGroupTextarea,
};
