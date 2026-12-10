import { Button } from "@haku/ui/components/button";

export function ButtonStates() {
  return (
    <>
      <Button disabled>Default</Button>
      <Button variant="outline" disabled>
        Outline
      </Button>
      <Button variant="destructive" disabled>
        Destructive
      </Button>
    </>
  );
}
