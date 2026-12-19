import { toast } from "@/components/ui/toast";

/** Thin wrapper over the shadcn (Base UI) toast so call sites stay short. */
export const notify = {
  success: (msg: string) => toast.add({ title: msg, type: "success" }),
  info: (msg: string) => toast.add({ title: msg, type: "info" }),
  warning: (msg: string) => toast.add({ title: msg, type: "warning" }),
  error: (msg: string) => toast.add({ title: msg, type: "error" }),
  action: (msg: string, actionLabel: string, onAction: () => void) => {
    const id = toast.add({
      title: msg,
      type: "success",
      timeout: 5000,
      actionProps: {
        children: actionLabel,
        onClick: () => {
          toast.close(id);
          onAction();
        },
      },
    });
    return id;
  },
};
