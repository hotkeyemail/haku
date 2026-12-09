"use client";

import * as React from "react";
import { RiCheckLine, RiEyeLine, RiEyeOffLine, RiFileCopyLine } from "@remixicon/react";
import { cn } from "cn";

import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
} from "@haku/ui/components/input-group";
import { Label } from "@haku/ui/components/label";
import { useCopy } from "@haku/ui/hooks/use-copy";

const MASK = "•";

export type CopyFieldProps = Omit<React.ComponentProps<"div">, "children" | "onCopy"> & {
  /** The text to show and copy. */
  value: string;
  /** The visible name of the field. Without it, pass `aria-label`. */
  label?: React.ReactNode;
  /** Mask the value, such as an API key, until the user reveals it. Copying never needs a reveal. */
  secret?: boolean;
  /** Called after the value was copied. */
  onCopy?: (value: string) => void;
  "aria-label"?: string;
};

/**
 * A read-only value with a copy icon button: a DNS record value, an SMTP host, a key. The icon
 * turns into a check after copying, as in CodeBlock. With `secret` the value is masked and an eye
 * button reveals it.
 */
function CopyField({
  value,
  label,
  secret = false,
  onCopy,
  className,
  "aria-label": ariaLabel,
  ...props
}: CopyFieldProps) {
  const id = React.useId();
  const [revealed, setRevealed] = React.useState(false);
  const { copied, copy } = useCopy();
  const masked = secret && !revealed;
  const noun = typeof label === "string" ? label.toLowerCase() : "value";

  return (
    <div data-slot="copy-field" className={cn("flex min-w-0 flex-col gap-2", className)} {...props}>
      {label && <Label htmlFor={id}>{label}</Label>}
      <InputGroup>
        <InputGroupInput
          id={id}
          readOnly
          value={masked ? MASK.repeat(Math.min(value.length, 32)) : value}
          aria-label={label ? undefined : ariaLabel}
          // Not a login field: keep password managers and autofill out of it.
          autoComplete="off"
          data-1p-ignore
          data-lpignore="true"
          spellCheck={false}
          onFocus={(e) => !masked && e.currentTarget.select()}
          className="truncate"
        />
        <InputGroupAddon align="inline-end" className="gap-1">
          {secret && (
            <InputGroupButton
              size="icon-xs"
              aria-label={revealed ? `Hide ${noun}` : `Show ${noun}`}
              aria-pressed={revealed}
              onClick={() => setRevealed((r) => !r)}
            >
              {revealed ? <RiEyeOffLine /> : <RiEyeLine />}
            </InputGroupButton>
          )}
          <InputGroupButton
            size="icon-xs"
            aria-label={copied ? "Copied" : `Copy ${noun}`}
            onClick={() => void copy(value).then((ok) => ok && onCopy?.(value))}
          >
            {copied ? <RiCheckLine /> : <RiFileCopyLine />}
          </InputGroupButton>
        </InputGroupAddon>
      </InputGroup>
      <span role="status" className="sr-only">
        {copied ? "Copied to clipboard" : ""}
      </span>
    </div>
  );
}

export { CopyField };
