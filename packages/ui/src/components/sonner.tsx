import { Toaster as Sonner, type ToasterProps } from "sonner";
import { StatusGlyph } from "@haku/ui/components/status-glyph";

// Pass `theme` from the app; the library does not own theme state.
const Toaster = ({ ...props }: ToasterProps) => {
  return (
    <Sonner
      className="toaster group"
      icons={{
        success: <StatusGlyph kind="success" />,
        info: <StatusGlyph kind="info" />,
        warning: <StatusGlyph kind="warning" />,
        error: <StatusGlyph kind="error" />,
        loading: <StatusGlyph kind="loading" />,
      }}
      style={
        {
          fontFamily: "var(--font-mono)",
          "--normal-bg": "var(--popover)",
          "--normal-text": "var(--popover-foreground)",
          "--normal-border": "var(--input)",
          "--border-radius": "var(--radius)",
        } as React.CSSProperties
      }
      toastOptions={{
        classNames: {
          toast: "cn-toast font-mono! shadow-none!",
          // The mark is wider than sonner's 16px icon slot: let it size itself and keep a gap.
          icon: "mr-3! ml-0! w-auto!",
        },
      }}
      {...props}
    />
  );
};

export { Toaster };
