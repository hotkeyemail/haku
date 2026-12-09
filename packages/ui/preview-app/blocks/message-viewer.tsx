"use client";

import { textVariants } from "@haku/ui/components/text";
import type { ComponentProps } from "react";

import { cn } from "@haku/ui/lib/utils";
import { CodeBlock } from "@haku/ui/components/code-block";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";
import { ScrollArea } from "@haku/ui/components/scroll-area";
import { StatusGlyph } from "@haku/ui/components/status-glyph";
import type { StatusGlyphKind } from "@haku/ui/components/status-glyph";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@haku/ui/components/tabs";
import { Text } from "@haku/ui/components/text";

/** The outcome of one authentication check, as the receiving server recorded it. */
export type AuthResult = "pass" | "fail" | "softfail" | "neutral" | "none";

export interface MessageAttachment {
  name: string;
  /** MIME type, such as `application/pdf`. */
  type: string;
  /** Display size, such as `84 KB`. */
  size: string;
  /** Where to download it. Without one the attachment is listed only. */
  href?: string;
}

export interface MessageViewerMessage {
  subject: string;
  from: string;
  to: readonly string[];
  cc?: readonly string[];
  /** The date as it should read, such as `9 Dec 2026, 12:04`. */
  date: string;
  messageId: string;
  /** Results of the receiving server's checks. A missing check shows as `none`. */
  auth?: Partial<Record<"spf" | "dkim" | "dmarc", AuthResult>>;
  /** The plain-text body. */
  text: string;
  /** The HTML body. Without it the HTML tab is disabled. */
  html?: string;
  /** The whole message as received: headers, a blank line, then the body. */
  raw: string;
  attachments?: readonly MessageAttachment[];
}

export interface MessageViewerProps extends Omit<ComponentProps<"article">, "children"> {
  message: MessageViewerMessage;
  /** Height of each body tab in px. Default 320. */
  bodyHeight?: number;
}

const AUTH_CHECKS = [
  ["spf", "SPF"],
  ["dkim", "DKIM"],
  ["dmarc", "DMARC"],
] as const;

const AUTH_KIND: Record<AuthResult, StatusGlyphKind> = {
  fail: "error",
  neutral: "neutral",
  none: "neutral",
  pass: "success",
  softfail: "warning",
};

/**
 * HTML mail is untrusted. The iframe is sandboxed with no permissions (no scripts, forms,
 * popups or same-origin access) and the document carries a policy that blocks every request,
 * so remote images and tracking pixels never load. Inline `data:` images and styles still work.
 */
const frameDocument = (html: string) =>
  `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'"><base target="_blank"><style>body{margin:12px;font:13px/1.5 ui-monospace,monospace;color:#111;background:#fff}img{max-width:100%}</style>${html}`;

/** The header lines of a raw message: everything before the first blank line. */
const rawHeaders = (raw: string) => raw.split(/\r?\n\r?\n/, 1)[0] ?? raw;

const Field = ({ name, children }: { name: string; children: React.ReactNode }) => (
  <>
    <Text variant="label" render={<dt />}>
      {name}
    </Text>
    <Text variant="body" render={<dd />} className="min-w-0 break-words">
      {children}
    </Text>
  </>
);

const AuthResults = ({ auth }: { auth: NonNullable<MessageViewerMessage["auth"]> }) => (
  <ul className="flex flex-wrap gap-x-4 gap-y-1">
    {AUTH_CHECKS.map(([key, name]) => {
      const result = auth[key] ?? "none";
      return (
        <li key={key} className={cn(textVariants({ size: "xs" }), "flex items-center gap-2")}>
          <StatusGlyph kind={AUTH_KIND[result]} />
          <span>{name}</span>
          <span className={textVariants({ tone: "muted" })}>{result}</span>
        </li>
      );
    })}
  </ul>
);

const Attachments = ({ items }: { items: readonly MessageAttachment[] }) => (
  <section aria-label="Attachments" className="flex flex-col gap-2">
    <Text variant="kicker" level={3}>
      Attachments
    </Text>
    <ul className="border border-border">
      {items.map((item) => (
        <li
          key={item.name}
          className={cn(
            textVariants({ size: "xs" }),
            "grid grid-cols-msg-row items-center gap-4 border-b border-border px-4 py-2 last:border-b-0",
          )}
        >
          {item.href === undefined ? (
            <span className="min-w-0 truncate">{item.name}</span>
          ) : (
            <a
              href={item.href}
              download={item.name}
              className="min-w-0 truncate underline decoration-dotted underline-offset-4 outline-none focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring"
            >
              {item.name}
            </a>
          )}
          <span className={textVariants({ tone: "muted" })}>{item.type}</span>
          <span className={cn(textVariants({ tone: "muted" }), "text-right tabular-nums")}>
            {item.size}
          </span>
        </li>
      ))}
    </ul>
  </section>
);

/**
 * A mail reader: the subject, a key/value block of the headers, the authentication results, then
 * the body as Text, HTML (sandboxed, no scripts, nothing remote) or Raw source, and the
 * attachments. Composed from `Tabs`, `Collapsible`, `ScrollArea`, `CodeBlock` and `StatusGlyph`.
 */
export const MessageViewer = ({
  message,
  bodyHeight = 320,
  className,
  ...props
}: MessageViewerProps) => {
  const { cc = [], attachments = [], auth } = message;
  return (
    <article
      data-slot="message-viewer"
      aria-label={message.subject}
      className={cn("flex min-w-0 flex-col gap-4", className)}
      {...props}
    >
      <Text variant="heading" level={2} size="lg">
        {message.subject}
      </Text>

      <dl className="grid grid-cols-meta gap-x-4 gap-y-1.5">
        <Field name="From">{message.from}</Field>
        <Field name="To">{message.to.join(", ")}</Field>
        {cc.length > 0 ? <Field name="Cc">{cc.join(", ")}</Field> : null}
        <Field name="Date">{message.date}</Field>
        <Field name="Message-ID">
          <span className={cn(textVariants({ size: "xs" }), "font-mono")}>{message.messageId}</span>
        </Field>
        {auth === undefined ? null : (
          <Field name="Auth">
            <AuthResults auth={auth} />
          </Field>
        )}
      </dl>

      <Collapsible>
        <CollapsibleTrigger>Raw headers</CollapsibleTrigger>
        <CollapsibleContent>
          <CodeBlock
            code={rawHeaders(message.raw)}
            language="text"
            filename="Headers"
            className="mt-2"
          />
        </CollapsibleContent>
      </Collapsible>

      <Tabs defaultValue="text">
        <TabsList>
          <TabsTrigger value="text">Text</TabsTrigger>
          <TabsTrigger value="html" disabled={message.html === undefined}>
            HTML
          </TabsTrigger>
          <TabsTrigger value="raw">Raw</TabsTrigger>
        </TabsList>
        <TabsContent value="text">
          <ScrollArea
            aria-label="Message text"
            className="border border-border"
            style={{ height: bodyHeight }}
          >
            <p
              className={cn(
                textVariants({ size: "xs" }),
                "px-4 py-3 leading-relaxed whitespace-pre-wrap",
              )}
            >
              {message.text}
            </p>
          </ScrollArea>
        </TabsContent>
        <TabsContent value="html">
          {message.html === undefined ? null : (
            <iframe
              title={`${message.subject}, HTML body`}
              sandbox=""
              referrerPolicy="no-referrer"
              srcDoc={frameDocument(message.html)}
              className="block w-full border border-border bg-paper"
              style={{ height: bodyHeight }}
            />
          )}
        </TabsContent>
        <TabsContent value="raw">
          <ScrollArea
            aria-label="Raw message"
            className="border border-border"
            style={{ height: bodyHeight }}
          >
            <CodeBlock
              code={message.raw}
              language="text"
              filename="Message source"
              className="border-0"
            />
          </ScrollArea>
        </TabsContent>
      </Tabs>

      {attachments.length > 0 ? <Attachments items={attachments} /> : null}
    </article>
  );
};
