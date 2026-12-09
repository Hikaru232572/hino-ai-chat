import { useRef, useState, type RefObject } from "react";
import * as Dialog from "@radix-ui/react-dialog";

export interface DeleteConversationDialogProps {
  deleteId: string | null;
  triggerRef: RefObject<HTMLButtonElement | null>;
  fallbackFocusRef: RefObject<HTMLTextAreaElement | null>;
  onClose: () => void;
  onConfirmDelete: (id: string) => Promise<void>;
}

export default function DeleteConversationDialog({
  deleteId,
  triggerRef,
  fallbackFocusRef,
  onClose,
  onConfirmDelete,
}: DeleteConversationDialogProps) {
  const [deleting, setDeleting] = useState(false);
  const cancelRef = useRef<HTMLButtonElement>(null);

  return (
    <Dialog.Root
      open={!!deleteId}
      onOpenChange={(open) => !open && !deleting && onClose()}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="confirm-overlay" />
        <Dialog.Content
          className="confirm-dialog"
          role="alertdialog"
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            cancelRef.current?.focus();
          }}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            if (triggerRef.current?.isConnected) triggerRef.current.focus();
            else fallbackFocusRef.current?.focus();
          }}
        >
          <Dialog.Title>删除这段对话？</Dialog.Title>
          <Dialog.Description>
            全部消息及原文索引将删除。此操作无法撤销。
          </Dialog.Description>
          <div>
            <button
              ref={cancelRef}
              className="secondary-button"
              disabled={deleting}
              onClick={onClose}
            >
              取消
            </button>
            <button
              className="danger-button"
              disabled={deleting}
              onClick={async () => {
                if (!deleteId) return;
                setDeleting(true);
                try {
                  await onConfirmDelete(deleteId);
                  onClose();
                } catch {
                  /* store displays error */
                } finally {
                  setDeleting(false);
                }
              }}
            >
              删除对话
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
