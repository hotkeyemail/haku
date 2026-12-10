import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogConfirmField,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@haku/ui/components/alert-dialog";
import { Button } from "@haku/ui/components/button";

export function AlertDialogTypeToConfirm() {
  return (
    <AlertDialog>
      <AlertDialogTrigger render={<Button variant="destructive" />}>
        Delete instance
      </AlertDialogTrigger>
      <AlertDialogContent confirmText="acme-main">
        <AlertDialogHeader>
          <AlertDialogTitle>Delete the instance acme-main?</AlertDialogTitle>
          <AlertDialogDescription>
            This deletes its domains, mail accounts and all mail. It cannot be undone.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogConfirmField />
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction>Delete instance</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
