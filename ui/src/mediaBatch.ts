import { inject, type InjectionKey, type Ref } from "vue";
import type { MediaItem } from "./api";
import { effective, mediaActivity, mediaStage } from "./domain";

export type BatchAction = "scrape" | "edit" | "copy" | "cancel" | "reset";
export type ScrapeScope = "new" | "again" | "all";
export const batchKey: InjectionKey<{
  selected: Ref<Map<string, MediaItem>>;
  open: (action: BatchAction) => void;
  running: Ref<boolean>;
}> = Symbol("media batch");
export function useMediaBatch() {
  return inject(batchKey)!;
}

export function skipReason(
  item: MediaItem,
  action: BatchAction,
  scope: ScrapeScope,
) {
  if (action === "cancel") {
    return item.activity_job_id &&
      ["scraping", "scrape_queued", "organizing", "organize_queued"].includes(
        item.activity ?? "",
      )
      ? ""
      : "没有可取消的刮削或整理任务";
  }
  if (action === "reset") {
    return item.activity_plan_id &&
      ["organize_attention", "organize_stale"].includes(item.activity ?? "")
      ? ""
      : "没有待重置的整理";
  }
  if (!item.identifier.trim()) return "尚未确认标识";
  if (action === "copy") return "";
  if (item.activity) return mediaActivity(item) || "正在处理";
  if (mediaStage(item) === "in_library") return "已入库，请在媒体库中操作";
  if (item.phase === "needs_attention") return "请先处理未完成的整理";
  if (item.phase === "unidentified" || item.identification?.kind === "unknown")
    return "尚未确认标识";
  if (action === "edit") return "";
  if (scope === "new" && mediaStage(item) !== "not_scraped") return "已刮削";
  if (scope === "again" && mediaStage(item) !== "scraped") return "未刮削";
  return "";
}

export function additions(
  item: MediaItem,
  field: "genre_norm" | "output_tags",
  values: string[],
) {
  const data = effective(item);
  const original =
    data[field] ?? (field === "genre_norm" ? data.genre : null) ?? [];
  if (!Array.isArray(original) || !original.every((v) => typeof v === "string"))
    throw Error("现有字段格式异常，请单独审阅");
  const extra = values.filter((v) => !original.includes(v));
  return extra.length ? [...original, ...extra] : undefined;
}
