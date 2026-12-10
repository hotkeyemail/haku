import { Button } from "@haku/ui/components/button";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@haku/ui/components/sheet";

export function SheetBasic() {
  return (
    <Sheet>
      <SheetTrigger render={<Button variant="outline" />}>Open details</SheetTrigger>
      <SheetContent>
        <SheetHeader>
          <SheetTitle>hello@example.com</SheetTitle>
          <SheetDescription>Mail account on the main instance, 1.2 GB used.</SheetDescription>
        </SheetHeader>
      </SheetContent>
    </Sheet>
  );
}
