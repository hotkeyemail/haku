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
      /** Text on a solid primary fill. */
      inverse: "text-primary-foreground",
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

/** The level of the document outline a heading sits at: 1 renders `<h1>`, 6 renders `<h6>`. */
type HeadingLevel = 1 | 2 | 3 | 4 | 5 | 6;
type TextVariantProps = Omit<VariantProps<typeof textVariants>, "variant">;
type SpanProps = useRender.ComponentProps<"span">;

/**
 * `heading` and `kicker` are headings, so they require the `level` of the document outline and
 * render `<h{level}>`. Every other variant rejects `level`.
 */
type TextProps = SpanProps &
  TextVariantProps &
  (
    | { variant: "heading" | "kicker"; level: HeadingLevel }
    | { variant?: Exclude<TextVariant, "heading" | "kicker">; level?: never }
  );

function defaultTag(variant: TextVariant, level: HeadingLevel | undefined) {
  if (level !== undefined) return `h${level}` as const;
  if (variant === "body" || variant === "muted") return "p";
  if (variant === "code") return "code";
  return "span";
}

/**
 * Every visible string. `variant` is the role (it picks the default element), `size` and `tone`
 * adjust it, and `render` replaces the element. `heading` and `kicker` require a `level`.
 */
function Text({ variant, level, size, tone, className, render, ...props }: TextProps) {
  const role = variant ?? "body";
  return useRender({
    defaultTagName: defaultTag(role, level),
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
export type { HeadingLevel, TextProps };
