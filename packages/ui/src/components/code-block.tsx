import { useEffect, useState } from "react";
import { useCopy } from "@haku/ui/hooks/use-copy";
import { createHighlighterCore, type HighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import { RiCheckLine, RiFileCopyLine } from "@remixicon/react";
import { Button } from "@haku/ui/components/button";
import { ScrollArea } from "@haku/ui/components/scroll-area";
import { cn } from "@haku/ui/lib/utils";
import { textVariants } from "@haku/ui/components/text";

/** The languages the block can colour. Others render as plain text. */
export type CodeBlockLanguage = "bash" | "css" | "html" | "json" | "text" | "tsx" | "typescript";

let highlighter: Promise<HighlighterCore> | undefined;

/** One shared highlighter. It loads only these grammars and two themes, on first use. */
function getHighlighter() {
  highlighter ??= createHighlighterCore({
    engine: createJavaScriptRegexEngine(),
    themes: [
      import("shiki/themes/github-light-default.mjs"),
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
  const { copied, copy: copyText } = useCopy();

  useEffect(() => {
    if (language === "text") return;
    let live = true;
    getHighlighter()
      .then((h) =>
        h.codeToHtml(source, {
          lang: language,
          themes: { light: "github-light-default", dark: "github-dark-default" },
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

  const copy = () => void copyText(source);

  const body = cn(
    textVariants({ size: "xs" }),
    "bg-transparent px-4 py-3 leading-relaxed shiki",
    lineNumbers && "code-lines",
  );

  return (
    <figure
      data-slot="code-block"
      className={cn(
        textVariants({ tone: "foreground" }),
        "flex flex-col border border-border",
        className,
      )}
      {...props}
    >
      {!bare && (
        <figcaption
          className={cn(
            textVariants({ size: "xs", tone: "muted" }),
            "flex h-9 items-center gap-3 border-b border-border pr-1.5 pl-4",
          )}
        >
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
      <ScrollArea orientation="horizontal" aria-label={filename ?? `${language} code`}>
        {html ? (
          <div className={body} dangerouslySetInnerHTML={{ __html: html }} />
        ) : (
          <pre className={body}>
            <code>{source}</code>
          </pre>
        )}
      </ScrollArea>
    </figure>
  );
}
