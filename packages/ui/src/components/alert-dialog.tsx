"use client";

import * as React from "react";
import { AlertDialog as AlertDialogPrimitive } from "@base-ui/react/alert-dialog";
import { cn } from "cn";

import { Button } from "@haku/ui/components/button";
import { Input } from "@haku/ui/components/input";
import { Label } from "@haku/ui/components/label";
import { textVariants } from "@haku/ui/components/text";

/** What the content shares with its confirm field and action: the typed text and the match. */
type ConfirmState = {
  confirmText: string | undefined;
  typed: string;
  setTyped: (value: string) => void;
  /** True when no text is required, or the typed text equals it exactly. */
  matches: boolean;
};

const ConfirmContext = React.createContext<ConfirmState>({
  confirmText: undefined,
  typed: "",
  setTyped: () => {},
  matches: true,
});

/**
 * A confirmation that interrupts the user: it cannot be dismissed by clicking outside. Use it for
 * destructive or irreversible actions. Pass `confirmText` to `AlertDialogContent` to make the user
 * type a resource name before `AlertDialogAction` is enabled.
 */
function AlertDialog({ ...props }: AlertDialogPrimitive.Root.Props) {
  return <AlertDialogPrimitive.Root data-slot="alert-dialog" {...props} />;
}

function AlertDialogTrigger({ ...props }: AlertDialogPrimitive.Trigger.Props) {
  return <AlertDialogPrimitive.Trigger data-slot="alert-dialog-trigger" {...props} />;
}

function AlertDialogPortal({ ...props }: AlertDialogPrimitive.Portal.Props) {
  return <AlertDialogPrimitive.Portal data-slot="alert-dialog-portal" {...props} />;
}

function AlertDialogOverlay({ className, ...props }: AlertDialogPrimitive.Backdrop.Props) {
  return (
    <AlertDialogPrimitive.Backdrop
      data-slot="alert-dialog-overlay"
      className={cn(
        "fixed inset-0 isolate z-50 bg-background/80 duration-100 data-open:animate-in data-open:fade-in-0 data-closed:animate-out data-closed:fade-out-0",
        className,
      )}
      {...props}
    />
  );
}

function AlertDialogContent({
  className,
  confirmText,
  children,
  ...props
}: AlertDialogPrimitive.Popup.Props & {
  /** The exact text the user must type before the action is enabled. */
  confirmText?: string;
}) {
  // The popup unmounts when it closes, so the typed text starts empty every time it opens.
  const [typed, setTyped] = React.useState("");
  const state = React.useMemo<ConfirmState>(
    () => ({
      confirmText,
      typed,
      setTyped,
      matches: confirmText === undefined || typed === confirmText,
    }),
    [confirmText, typed],
  );

  return (
    <AlertDialogPortal>
      <AlertDialogOverlay />
      <AlertDialogPrimitive.Popup
        data-slot="alert-dialog-content"
        className={cn(
          textVariants({ size: "xs", tone: "foreground" }),
          "fixed top-1/2 left-1/2 z-50 grid w-full max-w-dialog -translate-x-1/2 -translate-y-1/2 gap-4 border border-input bg-popover p-4 leading-relaxed duration-100 outline-none sm:max-w-sm data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      >
        <ConfirmContext.Provider value={state}>{children}</ConfirmContext.Provider>
      </AlertDialogPrimitive.Popup>
    </AlertDialogPortal>
  );
}

function AlertDialogHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-dialog-header"
      className={cn("flex flex-col gap-1 text-left", className)}
      {...props}
    />
  );
}

function AlertDialogFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-dialog-footer"
      className={cn("flex flex-col-reverse gap-3 sm:flex-row sm:justify-end", className)}
      {...props}
    />
  );
}

function AlertDialogTitle({ className, ...props }: AlertDialogPrimitive.Title.Props) {
  return (
    <AlertDialogPrimitive.Title
      data-slot="alert-dialog-title"
      className={cn(textVariants({ variant: "heading", size: "sm" }), "font-medium", className)}
      {...props}
    />
  );
}

function AlertDialogDescription({ className, ...props }: AlertDialogPrimitive.Description.Props) {
  return (
    <AlertDialogPrimitive.Description
      data-slot="alert-dialog-description"
      className={cn(
        textVariants({ variant: "muted", size: "xs" }),
        "leading-relaxed *:[strong]:font-medium *:[strong]:fg-foreground",
        className,
      )}
      {...props}
    />
  );
}

/**
 * The text field of a type-to-confirm dialog. Needs `confirmText` on `AlertDialogContent`. Enter
 * confirms once the text matches.
 */
function AlertDialogConfirmField({
  className,
  label,
  ...props
}: Omit<React.ComponentProps<"input">, "value" | "onChange" | "type"> & {
  /** Replaces the default label, "Type <text> to confirm". */
  label?: React.ReactNode;
}) {
  const { confirmText, typed, setTyped, matches } = React.useContext(ConfirmContext);
  const id = React.useId();
  if (confirmText === undefined) return null;

  return (
    <div data-slot="alert-dialog-confirm-field" className={cn("flex flex-col gap-2", className)}>
      <Label htmlFor={id}>
        {label ?? (
          <span>
            Type{" "}
            <span className={cn(textVariants({ tone: "foreground" }), "bg-muted px-1.5 py-0.5")}>
              {confirmText}
            </span>{" "}
            to confirm
          </span>
        )}
      </Label>
      <Input
        id={id}
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || !matches) return;
          e.preventDefault();
          e.currentTarget
            .closest<HTMLElement>("[data-slot=alert-dialog-content]")
            ?.querySelector<HTMLElement>("[data-slot=alert-dialog-action]")
            ?.click();
        }}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        {...props}
      />
    </div>
  );
}

/** The confirming button. It closes the dialog, and is disabled until a required text matches. */
function AlertDialogAction({
  className,
  variant = "destructive",
  size = "default",
  disabled,
  ...props
}: AlertDialogPrimitive.Close.Props &
  Pick<React.ComponentProps<typeof Button>, "variant" | "size">) {
  const { matches } = React.useContext(ConfirmContext);
  return (
    <AlertDialogPrimitive.Close
      data-slot="alert-dialog-action"
      className={className}
      disabled={disabled || !matches}
      render={<Button variant={variant} size={size} />}
      {...props}
    />
  );
}

function AlertDialogCancel({
  className,
  variant = "outline",
  size = "default",
  ...props
}: AlertDialogPrimitive.Close.Props &
  Pick<React.ComponentProps<typeof Button>, "variant" | "size">) {
  return (
    <AlertDialogPrimitive.Close
      data-slot="alert-dialog-cancel"
      className={className}
      render={<Button variant={variant} size={size} />}
      {...props}
    />
  );
}

export {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogConfirmField,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogOverlay,
  AlertDialogPortal,
  AlertDialogTitle,
  AlertDialogTrigger,
};
