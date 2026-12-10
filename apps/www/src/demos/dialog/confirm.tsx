import { Button } from "@haku/ui/components/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@haku/ui/components/dialog";

export function DialogConfirm() {
  return (
    <Dialog>
      <DialogTrigger render={<Button variant="outline" />}>Open dialog</DialogTrigger>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Remove example.com?</DialogTitle>
          <DialogDescription>Mail accounts on this domain stop receiving mail.</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <DialogClose render={<Button variant="outline" />}>Cancel</DialogClose>
          <Button variant="destructive">Remove domain</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
