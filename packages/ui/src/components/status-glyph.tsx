import { textVariants } from "@haku/ui/components/text";
import { cn } from "cn";
import { Spinner } from "@haku/ui/components/spinner";

type Kind = "success" | "error" | "warning" | "info" | "neutral" | "loading";

/** The mark for each kind: one character in brackets, three wide for all. */
const STATUS_GLYPHS = {
  success: "✓",
  error: "×",
  warning: "!",
  info: "i",
  neutral: "·",
  loading: "·",
} as const satisfies Record<Kind, string>;

const STATUS_GLYPH_COLORS = {
  success: textVariants({ tone: "success" }),
  error: textVariants({ tone: "destructive" }),
  warning: textVariants({ tone: "warning" }),
  info: textVariants({ tone: "info" }),
  neutral: textVariants({ tone: "muted" }),
  loading: textVariants({ tone: "warning" }),
} as const satisfies Record<Kind, string>;

/**
 * A state drawn as a bracketed mark, such as `[✓]` or `[!]`, coloured by kind. `loading`
 * puts a braille Spinner in the brackets. Shared by Alert, Toast and StatusMark.
 */
function StatusGlyph({ kind, className, ...props }: React.ComponentProps<"span"> & { kind: Kind }) {
  return (
    <span
      aria-hidden
      data-slot="status-glyph"
      data-kind={kind}
      className={cn(
        textVariants({ size: "xs" }),
        "inline-flex shrink-0 items-center font-mono leading-none whitespace-nowrap",
        STATUS_GLYPH_COLORS[kind],
        className,
      )}
      {...props}
    >
      [
      {kind === "loading" ? (
        <Spinner aria-hidden aria-label={undefined} role={undefined} />
      ) : (
        STATUS_GLYPHS[kind]
      )}
      ]
    </span>
  );
}

export { StatusGlyph, STATUS_GLYPHS, STATUS_GLYPH_COLORS, type Kind as StatusGlyphKind };
