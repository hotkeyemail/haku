import { useState } from "react";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@haku/ui/components/combobox";
import { Field, FieldLabel } from "@haku/ui/components/field";

const domains = [
  "example.com",
  "acme.dev",
  "mail.studio",
  "northwind.io",
  "studio.example",
  "support.example.org",
];

export function ComboboxBasic() {
  const [value, setValue] = useState<string | null>("example.com");
  return (
    <Field className="w-72">
      <FieldLabel htmlFor="demo-domain">Domain</FieldLabel>
      <Combobox items={domains} value={value} onValueChange={setValue} autoHighlight>
        <ComboboxInput id="demo-domain" placeholder="Search domains" showClear />
        <ComboboxContent>
          <ComboboxEmpty>No domain matches.</ComboboxEmpty>
          <ComboboxList>
            {(item: string) => (
              <ComboboxItem key={item} value={item}>
                {item}
              </ComboboxItem>
            )}
          </ComboboxList>
        </ComboboxContent>
      </Combobox>
    </Field>
  );
}
