export function shouldSend(
  key: string,
  shift: boolean,
  composing: boolean,
  keyCode: number,
): boolean {
  return key === "Enter" && !shift && !composing && keyCode !== 229;
}
export interface AppendTarget {
  id: string;
  conversationId: string;
  content: string;
  status: string;
  /** Last applied per-run event sequence, if the stream carries one. */
  lastSeq?: number;
}
export interface StreamEventPortion {
  messageId: string;
  conversationId: string;
  delta: string | null;
  seq?: number;
}
/**
 * Append a streamed delta to the assistant row. A monotonically increasing
 * `seq` guards against duplicated or out-of-order deliveries of the same
 * event: any seq that is not strictly greater than the last applied one is
 * dropped, so a retried channel cannot double-count text.
 */
export function appendEvent<T extends AppendTarget>(
  row: T,
  event: StreamEventPortion,
): T {
  if (
    row.id !== event.messageId ||
    row.conversationId !== event.conversationId ||
    row.status !== "streaming"
  )
    return row;
  if (event.seq !== undefined) {
    const last = row.lastSeq ?? 0;
    if (event.seq <= last) return row;
  }
  return {
    ...row,
    content: row.content + (event.delta ?? ""),
    ...(event.seq !== undefined ? { lastSeq: event.seq } : {}),
  };
}