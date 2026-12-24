import { useEffect } from "react";
import { openChat, useApp, usePcData, usualChat } from "../state";
import { ChatPage } from "./Chat";
import { Ending } from "./ending";

export function Chats() {
  const chat = useApp((s) => s.chat);
  const phone = useApp((s) => s.phone);
  const pc = useApp((s) => s.pc);
  const { chats } = usePcData();
  // A phone has room for the list or one chat, so it starts with the list.
  useEffect(() => {
    const first = !chat && !phone && usualChat();
    if (first) openChat(first, true);
  }, [chat, phone, pc, chats]);
  return (
    <>
      <ChatPage id={chat} />
      <Ending />
    </>
  );
}
