// The @haku/ui blocks page: composed pieces built from components, one documented section each.
import { cn } from "@haku/ui/lib/utils";
import { textVariants } from "@haku/ui/components/text";
import { ProgressBar } from "@haku/ui/components/progress-bar";
import { MessageViewer } from "./blocks/message-viewer";
import { StatTile } from "./blocks/stat-tile";
import { accounts, mail, received14 } from "./demo-data";
import { Example, makeDoc, numberOf } from "./gallery-kit";
export { slug } from "./gallery-kit";

export const blockSections = ["Message viewer", "Stat tile"] as const;

export const blockNum = (s: (typeof blockSections)[number]) => numberOf(blockSections, s);

const Doc = makeDoc(blockSections);

const imp = (names: string, file: string) => `import { ${names} } from "./blocks/${file}"`;

export function BlocksGallery() {
  return (
    <div
      className={cn(
        textVariants({ size: "sm" }),
        "mx-auto flex w-full min-w-0 max-w-4xl flex-col gap-16 px-4 py-6 sm:px-10 sm:py-10",
      )}
    >
      <Doc
        name="Message viewer"
        use="Read one message: the headers, who authenticated it, the body as text, HTML or raw source, and its attachments. HTML mail is untrusted, so it renders in a sandboxed frame with no scripts and no remote content."
        imports={[imp("MessageViewer", "message-viewer")]}
      >
        <Example label="With HTML, attachments and a failing check" className="block">
          {mail[0] && <MessageViewer message={mail[0]} />}
        </Example>
        <Example label="Plain text only, no checks recorded" className="block">
          {mail[3] && <MessageViewer message={mail[3]} bodyHeight={160} />}
        </Example>
      </Doc>

      <Doc
        name="Stat tile"
        use="Lead an overview with one figure: what it counts, the value, how it changed and, if useful, its trend. It is a Card, so tiles sit in a grid."
        imports={[imp("StatTile", "stat-tile")]}
      >
        <Example label="Change, trend and small print" className="grid gap-4 sm:grid-cols-3">
          <StatTile
            label="Received today"
            value="1,284"
            delta={12}
            deltaLabel="on yesterday"
            trend={received14}
            trendLabel="Mail received per day, last 14 days"
          />
          <StatTile
            label="Bounce rate"
            value="1.2%"
            delta={-8}
            deltaGood="down"
            deltaLabel="on last week"
          />
          <StatTile
            label="Mail accounts"
            value={accounts.length}
            description="1 never signed in"
            descriptionTone="warning"
          />
        </Example>
        <Example
          label="Kicker label, extra content and loading"
          className="grid gap-4 sm:grid-cols-3"
        >
          <StatTile label="Storage" kicker value="1.4 GB">
            <ProgressBar label="Storage used" hideLabel value={14} color="var(--foreground)" />
          </StatTile>
          <StatTile label="Deferred" value="38" delta={0} deltaLabel="on yesterday" />
          <StatTile label="Loading" value="0" loading />
        </Example>
      </Doc>
    </div>
  );
}
