import { Alert, AlertDescription, AlertTitle } from "@haku/ui/components/alert";
import { Text } from "@haku/ui/components/text";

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
            <Text render={<li />}>SPF record is missing</Text>
            <Text render={<li />}>DKIM selector haku1 does not resolve</Text>
          </ul>
        </AlertDescription>
      </Alert>
    </div>
  );
}
