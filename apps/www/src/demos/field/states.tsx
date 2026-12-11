import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";

export function FieldStates() {
  return (
    <FieldGroup className="w-full max-w-md">
      <Field>
        <FieldLabel htmlFor="field-domain">Domain</FieldLabel>
        <Input id="field-domain" placeholder="example.org" />
        <FieldDescription>Without www or a path.</FieldDescription>
      </Field>
      <Field data-invalid="true">
        <FieldLabel htmlFor="field-address">Address</FieldLabel>
        <Input id="field-address" aria-invalid defaultValue="hello@" />
        <FieldError>Add the domain after @.</FieldError>
      </Field>
    </FieldGroup>
  );
}
