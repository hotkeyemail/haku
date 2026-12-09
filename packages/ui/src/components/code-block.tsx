import { useEffect, useState } from "react";
import { createHighlighterCore, type HighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import { RiCheckLine, RiFileCopyLine } from "@remixicon/react";
import { Button } from "@haku/ui/components/button";
import { cn } from "@haku/ui/lib/utils";

/** The languages the block can colour. Others render as plain text. */
export type CodeBlockLanguage = "bash" | "css" | "html" | "json" | "text" | "tsx" | "typescript";

let highlighter: Promise<HighlighterCore> | undefined;

/** One shared highlighter. It loads only these grammars and two themes, on first use. */
function getHighlighter() {
  highlighter ??= createHighlighterCore({
    engine: createJavaScriptRegexEngine(),
    themes: [
      import("shiki/themes/github-light.mjs"),
      import("shiki/themes/github-dark-default.mjs"),
    ],
    langs: [
      import("shiki/langs/bash.mjs"),
      import("shiki/langs/css.mjs"),
      import("shiki/langs/html.mjs"),
      import("shiki/langs/json.mjs"),
      import("shiki/langs/tsx.mjs"),
      import("shiki/langs/typescript.mjs"),
    ],
  });
  return highlighter;
}

export type CodeBlockProps = Omit<React.ComponentProps<"figure">, "children"> & {
  /** The source to show and copy. */
  code: string;
  language?: CodeBlockLanguage;
  /** Shown in the header, in sentence case as written. Without it the header shows the language. */
  filename?: string;
  lineNumbers?: boolean;
  /** Hide the header, and the copy button with it, for one-line snippets. */
  bare?: boolean;
};

/** Source code with syntax colours, an optional filename and a copy icon button. */
export function CodeBlock({
  code,
  language = "typescript",
  filename,
  lineNumbers = false,
  bare = false,
  className,
  ...props
}: CodeBlockProps) {
  const source = code.replace(/\n$/, "");
  const [html, setHtml] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (language === "text") return;
    let live = true;
    getHighlighter()
      .then((h) =>
        h.codeToHtml(source, {
          lang: language,
          themes: { light: "github-light", dark: "github-dark-default" },
          defaultColor: false,
        }),
      )
      .then((out) => {
        if (live) setHtml(out);
      })
      .catch(() => {
        if (live) setHtml(null);
      });
    return () => {
      live = false;
    };
  }, [source, language]);

  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(t);
  }, [copied]);

  const copy = () => {
    navigator.clipboard.writeText(source).then(
      () => setCopied(true),
      () => setCopied(false),
    );
  };

  const body = cn(
    "overflow-x-auto bg-transparent px-4 py-3 text-xs leading-relaxed",
    "[&_pre]:bg-transparent! [&_pre]:font-[inherit] [&_code]:font-[inherit]",
    "[&_span]:text-(--shiki-light) dark:[&_span]:text-(--shiki-dark)",
    lineNumbers &&
      "[&_code]:[counter-reset:line] [&_.line]:before:mr-4 [&_.line]:before:inline-block [&_.line]:before:w-4 [&_.line]:before:text-right [&_.line]:before:text-muted-foreground [&_.line]:before:select-none [&_.line]:before:content-[counter(line)] [&_.line]:before:[counter-increment:line]",
  );

  return (
    <figure
      data-slot="code-block"
      className={cn("flex flex-col border border-border text-foreground", className)}
      {...props}
    >
      {!bare && (
        <figcaption className="flex h-9 items-center gap-3 border-b border-border pr-1.5 pl-4 text-xs text-muted-foreground">
          <span className="truncate">{filename ?? language}</span>
          <Button
            variant="outline"
            size="icon-xs"
            className="ml-auto"
            aria-label={copied ? "Copied" : "Copy code"}
            onClick={copy}
          >
            {copied ? <RiCheckLine /> : <RiFileCopyLine />}
          </Button>
        </figcaption>
      )}
      {html ? (
        <div className={body} dangerouslySetInnerHTML={{ __html: html }} />
      ) : (
        <pre className={body}>
          <code>{source}</code>
        </pre>
      )}
    </figure>
  );
}
