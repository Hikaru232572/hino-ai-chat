export function shouldSend(
  key: string,
  shift: boolean,
  composing: boolean,
  keyCode: number,
): boolean {
  return key === "Enter" && !shift && !composing && keyCode !== 229;
}
export function appendEvent<
  T extends {
    id: string;
    conversationId: string;
    content: string;
    status: string;
  },
>(
  row: T,
  event: { messageId: string; conversationId: string; delta: string },
): T {
  if (
    row.id !== event.messageId ||
    row.conversationId !== event.conversationId ||
    row.status !== "streaming"
  )
    return row;
  return { ...row, content: row.content + event.delta };
}
