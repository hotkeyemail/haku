import type { ComponentProps } from "react";
import { cn } from "cn";

/**
 * The Haku mark, drawn from the maintainer's `logo.svg`. It is filled with `currentColor`, so it
 * takes the text colour around it in either theme. Size it with `className`. It is decorative
 * unless it gets a `label`, which becomes its accessible name.
 */
function Logo({ label, className, ...props }: ComponentProps<"svg"> & { label?: string }) {
  const labelled = label !== undefined;
  return (
    <svg
      data-slot="logo"
      viewBox="0 0 65 65"
      fill="currentColor"
      role={labelled ? "img" : undefined}
      aria-label={label}
      aria-hidden={labelled ? undefined : true}
      focusable="false"
      className={cn("shrink-0", className)}
      {...props}
    >
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M9 5H56L59 8V60H37V52H28V60H6V8L9 5ZM14 21V28H51V21H14Z"
      />
    </svg>
  );
}

export { Logo };
