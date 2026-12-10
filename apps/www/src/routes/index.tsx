import { Link, createFileRoute } from "@tanstack/react-router";
import { Button } from "@haku/ui/components/button";
import { Logo } from "@haku/ui/components/logo";
import { PageHeader, PageHeaderTitle } from "@haku/ui/components/page-header";
import { Text } from "@haku/ui/components/text";

export const Route = createFileRoute("/")({
  component: Home,
});

function Home() {
  return (
    <main className="flex flex-col gap-4 px-4 py-8">
      <PageHeader>
        <PageHeaderTitle aria-label="Haku">
          <Logo className="size-10" />
          <Text render={<span />} size="xl" tone="foreground" className="font-bold">
            haku.
          </Text>
        </PageHeaderTitle>
      </PageHeader>
      <Text size="lg">
        Haku is an open-source platform that makes creating and managing email infrastructure as
        simple as creating a database or deploying an application.
      </Text>
      <div className="flex gap-4">
        <Button variant="link" render={<a href="https://github.com/hotkeyemail/haku">GitHub</a>} />
        <Button variant="link" render={<Link to="/design">Design guidelines</Link>} />
      </div>
    </main>
  );
}
