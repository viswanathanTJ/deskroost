import type { ReactNode } from "react";
import { copyText } from "./files-api";
import { toCopy } from "./paths";
import { Icon, toast } from "./ui";

export const copied = async (text: string) => {
  if (await copyText(text)) toast("Copied", "ok");
};
/** Code or a command with a button that copies all of it. It appears under the mouse, and on a phone after a tap on the box. */
export const CopyBox = ({ text, children }: { text: string; children: ReactNode }) => (
  <div
    className="cbox"
    onClick={(e) => {
      // A finger points at nothing. The button stays until the next tap elsewhere.
      if ((e.nativeEvent as PointerEvent).pointerType === "touch") e.currentTarget.querySelector<HTMLElement>(".ccopy")?.focus({ preventScroll: true });
    }}
  >
    {children}
    <button className="ccopy" aria-label="Copy" title="Copy" onClick={() => void copied(toCopy(text))}>
      <Icon name="copy" />
    </button>
  </div>
);
export const copyBox = (text: string, box: ReactNode) => <CopyBox text={text}>{box}</CopyBox>;
