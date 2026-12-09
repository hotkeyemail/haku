import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";
import { StatusGlyph, type StatusGlyphKind } from "@haku/ui/components/status-glyph";
import { textVariants } from "@haku/ui/components/text";

const alertVariants = cva(
  [
    textVariants({ size: "xs" }),
    "group/alert relative grid w-full gap-0.5 border px-3 py-3 text-left has-data-[slot=alert-action]:relative has-data-[slot=alert-action]:pr-16 cols-auto-fill gap-x-3",
  ],
  {
    variants: {
      variant: {
        default: cn(textVariants({ tone: "foreground" }), "bg-card"),
        info: cn(textVariants({ tone: "foreground" }), "border-info/40 bg-card"),
        success: cn(textVariants({ tone: "foreground" }), "border-success/40 bg-card"),
        warning: cn(textVariants({ tone: "foreground" }), "border-warning/40 bg-card"),
        destructive: cn(
          textVariants({ tone: "destructive" }),
          "border-destructive/40 bg-card *:data-[slot=alert-description]:fg-destructive",
        ),
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

type Variant = NonNullable<VariantProps<typeof alertVariants>["variant"]>;

/** The mark each variant shows. Every alert has one; `default` is the neutral `[·]`. */
const variantGlyph: Record<Variant, StatusGlyphKind> = {
  default: "neutral",
  info: "info",
  success: "success",
  warning: "warning",
  destructive: "error",
};

function Alert({
  className,
  variant,
  children,
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof alertVariants>) {
  return (
    <div
      data-slot="alert"
      role="alert"
      className={cn(alertVariants({ variant }), className)}
      {...props}
    >
      <StatusGlyph
        kind={variantGlyph[variant ?? "default"]}
        className="row-span-2 self-start pt-px"
      />
      {children}
    </div>
  );
}

function AlertTitle({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-title"
      className={cn(
        "col-start-2 font-medium [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:fg-foreground",
        className,
      )}
      {...props}
    />
  );
}

function AlertDescription({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-description"
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "col-start-2 leading-relaxed text-balance md:text-pretty [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:fg-foreground [&_p:not(:last-child)]:mb-2",
        className,
      )}
      {...props}
    />
  );
}

function AlertAction({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-action"
      className={cn("absolute top-1.5 right-1.5", className)}
      {...props}
    />
  );
}

export { Alert, AlertTitle, AlertDescription, AlertAction };
