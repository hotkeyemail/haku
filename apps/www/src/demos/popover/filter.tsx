import { Button } from "@haku/ui/components/button";
import { Checkbox } from "@haku/ui/components/checkbox";
import { Field, FieldLabel } from "@haku/ui/components/field";
import {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverFooter,
  PopoverHeader,
  PopoverTitle,
  PopoverTrigger,
} from "@haku/ui/components/popover";

export function PopoverFilter() {
  return (
    <Popover>
      <PopoverTrigger render={<Button variant="outline" />}>Filter</PopoverTrigger>
      <PopoverContent align="start">
        <PopoverHeader>
          <PopoverTitle>Filter mail accounts</PopoverTitle>
          <PopoverDescription>Show only the accounts that match.</PopoverDescription>
        </PopoverHeader>
        <Field orientation="horizontal">
          <Checkbox id="popover-never" />
          <FieldLabel htmlFor="popover-never">Never signed in</FieldLabel>
        </Field>
        <PopoverFooter>
          <Button variant="outline" size="sm">
            Clear
          </Button>
        </PopoverFooter>
      </PopoverContent>
    </Popover>
  );
}
