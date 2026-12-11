import { Alert, AlertAction, AlertDescription, AlertTitle } from "@haku/ui/components/alert";
import { Button } from "@haku/ui/components/button";

export function AlertActions() {
  return (
    <div className="flex w-full flex-col gap-3">
      <Alert variant="destructive" className="py-4 pr-16!">
        <AlertTitle>example.com is missing its DMARC record</AlertTitle>
        <AlertDescription>
          Mail from this domain may land in spam until you add it.
        </AlertDescription>
        <AlertAction className="top-1/2 right-4 -translate-y-1/2">
          <Button variant="outline" size="sm">
            Fix it
          </Button>
        </AlertAction>
      </Alert>
      <Alert variant="warning" className="py-4 pr-16!">
        <AlertTitle>Your plan is nearly full</AlertTitle>
        <AlertAction className="top-1/2 right-4 -translate-y-1/2">
          <Button variant="outline" size="sm">
            Upgrade
          </Button>
        </AlertAction>
      </Alert>
    </div>
  );
}
