import { text, type Media, type MediaItem, type Job, type Metadata, type Plan } from "./api";
export const fieldLabels: Record<string, string> = {
  title: "标题",
  ori_title: "原始标题",
  dvdid: "DVD 番号",
  cid: "CID",
  plot: "简介",
  actress: "演员",
  genre: "分类",
  genre_norm: "规范分类",
  output_tags: "标签",
  publish_date: "发行日期",
  duration: "时长（分钟）",
  score: "评分",
  serial: "系列",
  director: "导演",
  producer: "制作商",
  publisher: "发行商",
  uncensored: "无码状态",
  cover: "普通封面",
  big_cover: "高清封面",
  preview_pics: "剧照地址",
  actress_pics: "演员头像",
  genre_id: "来源分类编号",
  url: "来源页面",
  preview_video: "预告片",
  magnet: "磁力链接",
};
export const fieldGroups = [
  {
    id: "identity",
    title: "身份与标题",
    fields: ["title", "ori_title", "dvdid", "cid"],
  },
  {
    id: "content",
    title: "内容",
    fields: ["plot", "actress", "genre", "genre_norm", "output_tags"],
  },
  {
    id: "release",
    title: "发行资料",
    fields: [
      "publish_date",
      "duration",
      "score",
      "serial",
      "director",
      "producer",
      "publisher",
      "uncensored",
    ],
  },
  {
    id: "assets",
    title: "图片与资源",
    fields: ["cover", "big_cover", "preview_pics", "actress_pics"],
  },
  {
    id: "extra",
    title: "补充记录",
    fields: ["genre_id", "url", "preview_video", "magnet"],
  },
];
export const modeLabels: Record<string, string> = {
  copy: "复制，保留源文件",
  move: "移动，目标核对后删除源文件",
  hardlink: "硬链接，源与目标共享数据",
  metadata_only: "原地写入信息和图片，视频保持原位",
};
export const organizeActions: Record<string, string> = {
  copy: "复制文件",
  move: "移动文件",
  hardlink: "创建硬链接",
  metadata_only: "原地写入资料",
};
const stoppedOrganizeText = "整理已取消，文件操作已停止。";
export function organizeWasStopped(error?: string | null) {
  return error === "cancelled_at_safe_boundary" || error === "cancelled" || error === stoppedOrganizeText;
}
export function organizeErrorText(error?: string | null) {
  return organizeWasStopped(error) ? stoppedOrganizeText : error || "";
}
export const operationLabels: Record<string, string> = {
  media: "视频 / 字幕",
  nfo: "NFO 元数据",
  poster: "竖版封面",
  poster_copy: "分盘海报副本",
  fanart: "横版封面",
  extra_fanart: "剧照",
};
export function effective(media: Media): Metadata {
  return { ...(media.metadata as Metadata), ...(media.reviewed as Metadata) };
}
export function mediaTitle(media: Media) {
  return text(effective(media).title) || "尚无标题";
}
export const mediaStages = [
  { id: "not_scraped", label: "未刮削", icon: "sources" },
  { id: "scraped", label: "刮削完成", icon: "list" },
  { id: "in_library", label: "已入库", icon: "check" },
] as const;
const activityNames: Record<string, string> = {
  scrape_queued: "刮削排队",
  scraping: "刮削中",
  organize_queued: "整理排队",
  organizing: "整理中",
  organize_attention: "整理待核对",
  organize_stale: "资料或设置有变化，旧任务未执行",
  reset_queued: "重置排队",
  resetting: "正在重置",
};
export function mediaStage(item: MediaItem) {
  return mediaStages.find((stage) => stage.id === item.stage)?.id ||
    (text((item.metadata as Metadata).title).trim() ? "scraped" : "not_scraped");
}
export function mediaActivity(item: MediaItem) {
  return activityNames[item.activity ?? ""] || "";
}
export function mediaFollowup(item: MediaItem) {
  if (item.activity === "organize_stale" && item.activity_plan_id) {
    return { label: "重新预览", path: `/plans/${item.activity_plan_id}` };
  }
  if (item.activity === "organize_attention" && item.activity_plan_id) {
    return { label: "处理未完成的整理", path: `/plans/${item.activity_plan_id}` };
  }
  if (item.activity_job_id) {
    return { label: "查看进度", path: `/jobs/${item.activity_job_id}` };
  }
  if (item.phase === "needs_attention" || item.activity?.startsWith("organ")) {
    return { label: "查看整理详情", path: `/media/${item.id}/review?section=plans` };
  }
}
export function mediaNote(item: MediaItem) {
  if (item.phase === "organized" && mediaStage(item) !== "in_library") {
    return "文件已整理，媒体库尚未收录";
  }
  if (mediaStage(item) === "in_library" && ["review", "unscraped", "organized"].includes(item.phase)) {
    return "";
  }
  return phaseReason(item.phase);
}
export function phaseReason(phase: string) {
  return (
    (
      {
        needs_attention: "查看正在整理或需要核对的任务",
        unidentified: "确认文件标识后即可刮削",
        needs_review: "请确认文件分组或缺失文件",
        unscraped: "可以刮削标题、封面等资料",
        review: "可以审阅资料或整理文件",
        organized: "已有整理记录，可查看文件和历史",
      } as Record<string, string>
    )[phase] || "查看详情"
  );
}
export function formatDate(value: number | undefined) {
  return value
    ? new Date(value * 1000).toLocaleString(undefined, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
      })
    : "时间未知";
}
export function bytes(value: number) {
  if (!value) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const index = Math.min(4, Math.floor(Math.log(value) / Math.log(1024)));
  return `${(value / 1024 ** index).toFixed(index ? 1 : 0)} ${units[index]}`;
}
export function fileName(path?: string | null) {
  return path?.split(/[\\/]/).pop() || "";
}
export function displayPath(path?: string | null) {
  if (!path) return "";
  if (/^\\\\\?\\UNC\\/i.test(path)) return "\\\\" + path.slice(8);
  if (/^\\\\\?\\[a-z]:\\/i.test(path)) return path.slice(4);
  return path;
}
export function planObject(plan?: Plan, identifier?: string) {
  const source = plan?.operations.find(op => op.source)?.source || plan?.inputs?.[0]?.path;
  return identifier || fileName(source) || fileName(plan?.destination?.directory);
}
export function jobObject(job: Job, plan?: Plan) {
  const payload = job.payload as Metadata;
  const selection = payload.selection as Metadata | undefined;
  const names = job.target_names ?? {};
  if (payload.plan_id)
    return names[text(payload.plan_id)] || planObject(plan) || "原整理对象不可用";
  if (payload.library_id) return names[text(payload.library_id)] || "原工作目录不可用";
  if (payload.media_library_id) return names[text(payload.media_library_id)] || "原媒体库不可用";
  const movies = selection?.movie_ids;
  const ids = Array.isArray(movies) ? movies : payload.media_ids;
  if (Array.isArray(ids)) {
    const sample = ids.slice(0, 2).map(id => names[id]).filter(Boolean);
    const count = ids.length + (Array.isArray(movies) ? " 部影片" : " 个媒体条目");
    let target = sample.join("、");
    if (!target) target = ids.length === 1 ? "原影片不可用" : count;
    else if (ids.length > sample.length) target += ` 等 ${count}`;
    else if (ids.length > 1) target += `（共 ${count}）`;
    if (job.kind !== "rescrape_library") return target;
    const mode = payload.mode === "poster" ? "海报" : payload.mode === "nfo" ? "NFO" : "海报和 NFO";
    return `${target} · ${mode}`;
  }
  return [payload.source, payload.identifier].filter(Boolean).join(" · ") || "未记录任务对象";
}
