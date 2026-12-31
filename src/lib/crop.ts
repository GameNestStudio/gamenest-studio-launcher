// Crops a picked picture to the profile picture or banner size and encodes it as WebP (JPEG as fallback).
import type { ImageFormat, ImageKind } from "./types";

export const IMAGE_SIZES: Record<ImageKind, { width: number; height: number }> = {
  avatar: { width: 256, height: 256 },
  banner: { width: 1200, height: 400 },
};

export const MAX_FILE_BYTES = 5 * 1024 * 1024;
export const ACCEPTED_TYPES = ["image/jpeg", "image/png", "image/webp"];

const QUALITY = 0.85;

export type EncodeErrorCode = "file_too_large" | "file_unsupported" | "file_unreadable";

export class EncodeError extends Error {
  code: EncodeErrorCode;
  constructor(code: EncodeErrorCode) {
    super(code);
    this.name = "EncodeError";
    this.code = code;
  }
}

export function coverCrop(
  srcW: number,
  srcH: number,
  dstW: number,
  dstH: number,
): { sx: number; sy: number; sw: number; sh: number } {
  if (srcW * dstH > srcH * dstW) {
    const sw = Math.round((srcH * dstW) / dstH);
    return { sx: Math.floor((srcW - sw) / 2), sy: 0, sw, sh: srcH };
  }
  const sh = Math.round((srcW * dstH) / dstW);
  return { sx: 0, sy: Math.floor((srcH - sh) / 2), sw: srcW, sh };
}

export function pickFormat(blobType: string): ImageFormat | null {
  if (blobType === "image/webp") return "webp";
  if (blobType === "image/jpeg") return "jpeg";
  return null;
}

function toBlob(canvas: HTMLCanvasElement, type: string): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, type, QUALITY));
}

function readDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new EncodeError("file_unreadable"));
    reader.readAsDataURL(blob);
  });
}

/** `base64` is what `set_profile_image` sends; `dataUrl` is for the preview. */
export async function encodeImage(file: File, kind: ImageKind): Promise<{ base64: string; dataUrl: string }> {
  if (file.size > MAX_FILE_BYTES) throw new EncodeError("file_too_large");
  if (!ACCEPTED_TYPES.includes(file.type)) throw new EncodeError("file_unsupported");

  const { width, height } = IMAGE_SIZES[kind];

  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new EncodeError("file_unreadable");
  }

  let canvas: HTMLCanvasElement;
  let ctx: CanvasRenderingContext2D | null;
  try {
    canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    ctx = canvas.getContext("2d");
    if (!ctx) throw new EncodeError("file_unreadable");
    const { sx, sy, sw, sh } = coverCrop(bitmap.width, bitmap.height, width, height);
    ctx.drawImage(bitmap, sx, sy, sw, sh, 0, 0, width, height);
  } finally {
    bitmap.close();
  }

  // Safari cannot encode WebP and silently hands back PNG: fall back to JPEG,
  // and never let a PNG through (the server only accepts WebP or JPEG).
  let blob = await toBlob(canvas, "image/webp");
  let format = blob ? pickFormat(blob.type) : null;
  if (!blob || !format) {
    // JPEG has no transparency: put the picture on white instead of black.
    ctx.globalCompositeOperation = "destination-over";
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, width, height);
    blob = await toBlob(canvas, "image/jpeg");
    format = blob ? pickFormat(blob.type) : null;
  }
  if (!blob || !format) throw new EncodeError("file_unreadable");

  const dataUrl = await readDataUrl(blob);
  return { base64: dataUrl.slice(dataUrl.indexOf(",") + 1), dataUrl };
}
