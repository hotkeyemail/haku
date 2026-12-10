import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  InputGroupText,
} from "@haku/ui/components/input-group";
import { RiSearchLine } from "@remixicon/react";

export function InputGroupAddons() {
  return (
    <InputGroup className="w-full max-w-md">
      <InputGroupAddon>
        <RiSearchLine />
      </InputGroupAddon>
      <InputGroupInput aria-label="Search domains" placeholder="Search domains" />
      <InputGroupAddon align="inline-end">
        <InputGroupText>3 domains</InputGroupText>
      </InputGroupAddon>
    </InputGroup>
  );
}
