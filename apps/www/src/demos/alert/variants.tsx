import { Alert, AlertDescription, AlertTitle } from "@haku/ui/components/alert";

export function AlertVariants() {
  return (
    <div className="flex w-full flex-col gap-3">
      <Alert variant="info">
        <AlertTitle>Haku checks DNS every five minutes</AlertTitle>
        <AlertDescription>You can also check a record now from its domain page.</AlertDescription>
      </Alert>
      <Alert variant="success">
        <AlertTitle>example.com is verified</AlertTitle>
        <AlertDescription>MX, SPF, DKIM and DMARC all match.</AlertDescription>
      </Alert>
      <Alert variant="warning">
        <AlertTitle>DKIM key is 90 days old</AlertTitle>
        <AlertDescription>Rotate it soon to keep signing mail safely.</AlertDescription>
      </Alert>
      <Alert variant="destructive">
        <AlertTitle>example.com is missing its DMARC record</AlertTitle>
        <AlertDescription>
          Mail from this domain may land in spam until you add it.
        </AlertDescription>
      </Alert>
      <Alert>
        <AlertTitle>Neutral</AlertTitle>
        <AlertDescription>
          The default alert carries the neutral mark, for a note that is neither good nor bad.
        </AlertDescription>
      </Alert>
    </div>
  );
}
