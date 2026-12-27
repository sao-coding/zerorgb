import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Toaster, toast } from "@/components/ui/toast";
import { notify } from "@/lib/notify";
import "@/lib/i18n";

describe("Toast", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("renders a copyable code block for error/warning toasts with technical detail and omits it otherwise", async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

    const { unmount } = render(<Toaster />);

    const rawDetail =
      "community.lianli-universal-screen: usb:PCIROOT(0)#PCI(0201)#PCI3-2 is in use by another program (permission denied: error 5)";
    const detailId = notify.warning("Plugin could not open device.", { detail: rawDetail });

    const codeEl = await screen.findByText(rawDetail);
    expect(codeEl.tagName).toBe("CODE");
    expect(screen.getByText("Plugin could not open device.")).toHaveClass("select-text");
    expect(codeEl).toHaveClass("select-text");

    const copyBtn = screen.getByRole("button", { name: /copy technical details/i });
    fireEvent.click(copyBtn);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(rawDetail));
    await screen.findByRole("button", { name: /^copied$/i });

    toast.close(detailId);
    unmount();
  });

  it("does not render a code block or copy button when there is no technical detail", async () => {
    const { unmount } = render(<Toaster />);

    const plainId = notify.error("Plain validation error");
    const titleEl = await screen.findByText("Plain validation error");
    expect(titleEl).toHaveClass("select-text");
    expect(document.querySelector('[data-slot="toast-detail"]')).toBeNull();
    expect(screen.queryByRole("button", { name: /copy technical details/i })).toBeNull();

    toast.close(plainId);
    unmount();
  });
});
