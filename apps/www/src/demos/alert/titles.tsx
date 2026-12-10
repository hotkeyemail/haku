import { Alert, AlertDescription, AlertTitle } from "@haku/ui/components/alert";

export function AlertTitles() {
  return (
    <div className="flex w-full flex-col gap-3">
      <Alert variant="success">
        <AlertTitle>Changes saved</AlertTitle>
      </Alert>
      <Alert variant="info">
        <AlertTitle>The DNS check found 2 problems</AlertTitle>
        <AlertDescription>
          <ul className="list-inside list-disc">
            <li>SPF record is missing</li>
            <li>DKIM selector haku1 does not resolve</li>
          </ul>
        </AlertDescription>
      </Alert>
    </div>
  );
}
