import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { errorMessage } from "@/lib/api";
import type { ApiError } from "@/types/api";

export type MediaPreviewErrorCode = "missing" | "unsupported" | "too_large" | "not_file" | "io";

export interface MediaPreviewResult {
  url?: string;
  error?: string;
  errorCode?: MediaPreviewErrorCode;
}

interface CacheEntry {
  url?: string;
  error?: string;
  errorCode?: MediaPreviewErrorCode;
  refCount: number;
  disposed: boolean;
  listeners: Set<() => void>;
}

const previewCache = new Map<string, CacheEntry>();

function parseMediaError(raw: unknown): { errorCode: MediaPreviewErrorCode; error: string } {
  const error = errorMessage(raw);
  if (raw && typeof raw === "object") {
    switch ((raw as Partial<ApiError>).key) {
      case "errors.media.missing":
        return { errorCode: "missing", error };
      case "errors.media.unsupported":
        return { errorCode: "unsupported", error };
      case "errors.media.tooLarge":
        return { errorCode: "too_large", error };
      case "errors.media.notFile":
        return { errorCode: "not_file", error };
      case "errors.media.io":
        return { errorCode: "io", error };
      default:
        break;
    }
  }
  return { errorCode: "io", error };
}

function mimeTypeForPath(path: string): string {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  switch (ext) {
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    default:
      return "application/octet-stream";
  }
}

/**
 * Load a local media file (PNG/JPEG/GIF) via `read_media_preview` and return a ref-counted
 * Blob ObjectURL. Multiple consumers using the same `path` share one read and one ObjectURL.
 */
export function useMediaPreview(path?: string): MediaPreviewResult {
  // Results are tagged with their path, so a result for a previous path is never returned.
  const [loaded, setLoaded] = useState<{ path: string; result: MediaPreviewResult }>();

  useEffect(() => {
    if (!path) return;

    let cancelled = false;
    let entry = previewCache.get(path);
    const isNew = !entry;

    if (!entry) {
      entry = {
        refCount: 0,
        disposed: false,
        listeners: new Set(),
      };
      previewCache.set(path, entry);
    }

    entry.refCount += 1;
    const sync = () => {
      if (!cancelled) {
        setLoaded({ path, result: { url: entry.url, error: entry.error, errorCode: entry.errorCode } });
      }
    };
    entry.listeners.add(sync);

    if (isNew) {
      invoke<ArrayBuffer>("read_media_preview", { path })
        .then((buf) => {
          if (entry.disposed || entry.refCount <= 0) return;
          const url = URL.createObjectURL(new Blob([buf], { type: mimeTypeForPath(path) }));
          entry.url = url;
          entry.error = undefined;
          entry.errorCode = undefined;
          for (const listener of entry.listeners) listener();
        })
        .catch((err) => {
          if (entry.disposed || entry.refCount <= 0) return;
          const parsed = parseMediaError(err);
          entry.url = undefined;
          entry.error = parsed.error;
          entry.errorCode = parsed.errorCode;
          for (const listener of entry.listeners) listener();
        });
    }

    return () => {
      cancelled = true;
      entry.listeners.delete(sync);
      entry.refCount -= 1;
      if (entry.refCount <= 0) {
        entry.disposed = true;
        if (entry.url) URL.revokeObjectURL(entry.url);
        previewCache.delete(path);
      }
    };
  }, [path]);

  if (!path) return {};
  if (loaded?.path === path) return loaded.result;
  // Another consumer may already have loaded this path.
  const cached = previewCache.get(path);
  return cached ? { url: cached.url, error: cached.error, errorCode: cached.errorCode } : {};
}
