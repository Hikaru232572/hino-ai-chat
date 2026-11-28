import { bridge } from "./bridge";
import type { Bot } from "./types";

const cache = new Map<
  string,
  { version: string; value: Promise<string | null> }
>();
export function invalidateAvatar(id: string) {
  cache.delete(id);
}
export function pngDataUrl(bytes: number[]): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("无法读取头像。"));
    reader.readAsDataURL(
      new Blob([new Uint8Array(bytes)], { type: "image/png" }),
    );
  });
}
export function loadAvatar(bot: Bot): Promise<string | null> {
  if (!bot.hasAvatar) return Promise.resolve(null);
  const old = cache.get(bot.id);
  if (old?.version === bot.updatedAt) return old.value;
  const value = bridge
    .avatar(bot.id)
    .then((bytes) => (bytes ? pngDataUrl(bytes) : null))
    .catch(() => {
      cache.delete(bot.id);
      return null;
    });
  cache.set(bot.id, { version: bot.updatedAt, value });
  return value;
}
export async function prepareAvatar(file: File): Promise<number[]> {
  if (
    !["image/png", "image/jpeg", "image/webp"].includes(file.type) ||
    file.size > 5 * 1024 * 1024
  )
    throw new Error("请选择 5MiB 以内的 PNG、JPEG 或 WebP 图片。");
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new Error("无法解码图片，请选择其他图片。");
  }
  try {
    if (bitmap.width * bitmap.height > 40000000)
      throw new Error("图片尺寸过大，请先缩小后再选择。");
    const ratio = Math.min(1, 256 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * ratio));
    canvas.height = Math.max(1, Math.round(bitmap.height * ratio));
    const context = canvas.getContext("2d");
    if (!context) throw new Error("无法处理头像图片。");
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error("无法保存头像。"))),
        "image/png",
      ),
    );
    if (blob.size > 524288) throw new Error("头像过大，请选择其他图片。");
    return Array.from(new Uint8Array(await blob.arrayBuffer()));
  } finally {
    bitmap.close();
  }
}
