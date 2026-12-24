import { useCallback } from "react";
import type { Reply, Req } from "../../space";
import { hub, useApp } from "../../state";
import { toast } from "../../ui";

/** Asks the current PC. A refusal is shown and gives `null`. */
export function useAsk(): (req: Req) => Promise<Reply | null> {
  const pc = useApp((s) => s.pc);
  return useCallback(
    async (req) => {
      if (!pc) return null;
      try {
        return await hub.request(pc, { op: "space", ...req });
      } catch (e) {
        toast(e instanceof Error ? e.message : String(e), "err");
        return null;
      }
    },
    [pc],
  );
}
