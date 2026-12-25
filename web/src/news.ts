// A chat that needs an answer or has finished while the user looks at something else.

import type { Chat, PcId } from "./proto";

export interface News {
  id: string;
  pc: PcId;
  chat: Chat;
}

/** The cards after the chats of a PC have changed, the newest last. */
export function newsOf(shown: News[], pc: PcId, before: Chat[], now: Chat[]): News[] {
  const still = shown.flatMap((n) => {
    if (n.pc !== pc) return [n];
    const chat = now.find((c) => c.pid === n.chat.pid);
    // Answered in the meantime, or at work again.
    if (!chat || (chat.state !== n.chat.state && chat.state !== "unknown")) return [];
    return [chat.state === "unknown" ? n : { ...n, chat }];
  });
  const fresh = now.flatMap((chat): News[] => {
    const was = before.find((c) => c.pid === chat.pid)?.state;
    // From waiting to idle is what the user did.
    const tells = chat.state === "waiting" ? was === "running" || was === "idle" : chat.state === "idle" && was === "running";
    return tells ? [{ id: `${pc} ${chat.pid} ${chat.state}`, pc, chat }] : [];
  });
  return [...still.filter((n) => !fresh.some((f) => f.id === n.id)), ...fresh];
}
