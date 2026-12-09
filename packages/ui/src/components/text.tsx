import { mergeProps } from "@base-ui/react/merge-props";
import { useRender } from "@base-ui/react/use-render";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

/**
 * The one place text styles are defined. `variant` is the role of the text, `size` a step on the
 * fixed scale and `tone` its colour. Each variant has a default size, so `<Text variant="muted">`
 * is enough in most places; pass `size` only to step away from it.
 */
const textVariants = cva("", {
  variants: {
    variant: {
      /** Running text. */
      body: "text-foreground",
      /** Secondary running text. */
      muted: "text-muted-foreground",
      /** The name of a field, a column or a value. */
      label: "text-muted-foreground",
      /** A title. Sentence case. */
      heading: "font-heading text-foreground",
      /** A section heading: the only uppercase text besides the switch and menu group labels. */
      kicker: "kicker text-foreground",
      /** Inline code, a key or a record value. */
      code: "bg-muted px-1.5 py-0.5 text-foreground",
      /** Small print under or beside something else. */
      caption: "text-muted-foreground",
      /** A large figure, as on a stat card. */
      stat: "text-foreground tabular-nums",
    },
    size: {
      xs: "text-xs",
      sm: "text-sm",
      md: "text-base",
      lg: "text-lg",
      xl: "text-2xl",
    },
    tone: {
      default: "",
      foreground: "text-foreground",
      muted: "text-muted-foreground",
      success: "text-success",
      warning: "text-warning",
      destructive: "text-destructive",
      info: "text-info",
    },
  },
  defaultVariants: { tone: "default" },
});

type TextVariant = NonNullable<VariantProps<typeof textVariants>["variant"]>;
type TextSize = NonNullable<VariantProps<typeof textVariants>["size"]>;

const defaultSize: Record<TextVariant, TextSize> = {
  body: "sm",
  muted: "sm",
  label: "xs",
  heading: "sm",
  kicker: "xs",
  code: "xs",
  caption: "xs",
  stat: "xl",
};

function Text({
  variant,
  size,
  tone,
  className,
  render,
  ...props
}: useRender.ComponentProps<"span"> & VariantProps<typeof textVariants>) {
  const role = variant ?? "body";
  return useRender({
    defaultTagName: role === "code" ? "code" : "span",
    props: mergeProps<"span">(
      {
        className: cn(
          textVariants({ variant: role, size: size ?? defaultSize[role], tone }),
          className,
        ),
      },
      props,
    ),
    render,
    state: { slot: "text", variant: role },
  });
}

export { Text, textVariants };
