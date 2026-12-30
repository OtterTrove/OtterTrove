import { trackWait } from "./progress";
import { newIntentKey } from "./intent";
import createClient from "openapi-fetch";
import type { paths, components } from "./generated/api";
export type Media = components["schemas"]["Media"];
export type QueueRemoval = components["schemas"]["QueueRemoval"];
export type QueueRemovalResult = components["schemas"]["QueueRemovalResult"];
export type Job = components["schemas"]["Job"];
export type WorkDirectory = components["schemas"]["WorkDirectory"];
export type MediaLibrary = components["schemas"]["MediaLibrary"];
export type OutputRule = components["schemas"]["OutputRule"];
export type RuleField = components["schemas"]["RuleField"];
export type Destination = components["schemas"]["Destination"];
export type LibraryMovie = components["schemas"]["LibraryMovie"];
export type MovieDetail = components["schemas"]["MovieDetail"];
export type VideoInfo = components["schemas"]["VideoInfo"];
export type Plan = components["schemas"]["Plan"];
export type NfoRule = components["schemas"]["NfoRule"];
export type NfoSelection = components["schemas"]["NfoSelection"];
export type Settings = components["schemas"]["Settings"];
export type UpdateCheck = components["schemas"]["UpdateCheck"];
export type JobRequest = components["schemas"]["JobRequest"];
export type FileInfo = components["schemas"]["MediaFile"];
export type Metadata = Record<string, unknown>;
export interface MediaItem extends Media {
  file_count: number;
  phase: string;
  stage?: string;
  activity?: string;
  activity_plan_id?: string | null;
  activity_job_id?: string | null;
}
export interface Page<T> {
  items: T[];
  total: number;
  offset: number;
  limit: number;
}
export interface Detail {
  media: Media;
  files: FileInfo[];
  sources: {
    source: string;
    status: string;
    data: { raw?: Metadata; data?: Metadata };
    error?: string;
  }[];
  plans: { id: string; status: string; mode?: string; created_at?: number }[];
}
export interface Source {
  login_available?: boolean;
  login_state?:
    | "idle"
    | "opening"
    | "open"
    | "saved"
    | "cancelled"
    | "failed"
    | "expired";
  credentials_saved_at?: number | null;
  id: string;
  enabled: boolean;
  status: string;
  availability: string;
  error?: string;
  cooldown_until: number;
  observed_at: number | null;
  probe_status: "queued" | "running" | null;
  capabilities: {
    identifier_types: string[];
    fields: string[];
    probe: string;
    acceptance: string;
    extra_requests: boolean;
  };
}
export interface Summary {
  library_id: string;
  as_of: number;
  total: number;
  media_counts: Record<string, number>;
  stage_counts?: Record<string, number>;
  job_counts: Record<string, number>;
  attention: MediaItem[];
}
export class ApiError extends Error {
  constructor(
    message: string,
    public status: number,
  ) {
    super(message);
    this.name = "ApiError";
  }
}
let baseUrl = "",
  token = "",
  nativeToken = "";
let sessionRevision = 0;
let updatingPassword = false;
let expiryDuringUpdate = false;
export function setDesktopSession(session?: string) {
  if (nativeToken) token = session || nativeToken;
  sessionRevision++;
}
export const authEvents = new EventTarget();
function notifySessionExpired(revision: number) {
  if (revision !== sessionRevision) return;
  if (updatingPassword) expiryDuringUpdate = true;
  else authEvents.dispatchEvent(new Event("expired"));
}

export interface AuthStatus {
  initialized: boolean;
  desktop: boolean;
  authenticated: boolean;
  local_available: boolean;
  allow_local: boolean;
  has_password: boolean;
  automatic: boolean;
}

type PasswordUpdate =
  | { action: "change"; current_password: string; new_password: string }
  | { action: "remove"; current_password: string };
type PasswordUpdateResult = Pick<AuthStatus, "allow_local" | "has_password"> & {
  session?: string;
};

export async function updatePassword(update: PasswordUpdate) {
  if (updatingPassword) throw new Error("正在更新密码，请稍候。");
  const revision = sessionRevision;
  updatingPassword = true;
  expiryDuringUpdate = false;
  try {
    const { session, ...status } = await request<PasswordUpdateResult>(
      "/auth/password",
      { method: "PUT", body: JSON.stringify(update) },
    );
    setDesktopSession(session);
    return status;
  } finally {
    updatingPassword = false;
    if (expiryDuringUpdate) notifySessionExpired(revision);
    expiryDuringUpdate = false;
  }
}
export const client = createClient<paths>({ baseUrl: location.origin });
export async function bootstrap() {
  if ("__TAURI_INTERNALS__" in window) {
    const { invoke } = await import("@tauri-apps/api/core");
    const connection = await invoke<{ address: string; token: string }>(
      "connection",
    );
    baseUrl = connection.address;
    nativeToken = connection.token;
    if (!token) token = nativeToken;
  }
}
export type ExportKind = "backup" | "diagnostics";
export type RestoreSelection = { id: string; path: string };
export type RestoreOutcome =
  | {
      status: "restored";
      report: {
        recovery_backup: string;
        plans_needing_attention: number;
        paused_jobs: number;
      };
    }
  | { status: "failed" | "restart_failed"; message: string };

export async function prepareRestore() {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<RestoreSelection | null>("prepare_restore", { sessionToken: token });
}
export async function discardRestore(selectionId: string) {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("discard_restore", { selectionId });
}
export async function restoreDatabase(selectionId: string) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<RestoreOutcome>("restore_database", { selectionId, sessionToken: token });
}
export async function saveDesktopExport(kind: ExportKind, progress: import("@tauri-apps/api/core").Channel<[number,number|null]>): Promise<boolean> {
  const revision = sessionRevision;
  const { invoke } = await import("@tauri-apps/api/core");
  const result = await invoke<"saved" | "cancelled" | "unauthorized">(
    "save_export",
    { kind, progress, sessionToken: token },
  );
  if (result === "unauthorized") {
    notifySessionExpired(revision);
    throw new ApiError("请先登录", 401);
  }
  return result === "saved";
}
export function requestResponse(path:string, options:RequestInit={}) {
  return trackWait(()=>fetchResponse(path,options));
}
async function fetchResponse(
  path: string,
  options: RequestInit = {},
): Promise<Response> {
  const revision = sessionRevision;
  const response = await fetch(baseUrl + "/api/v1" + path, {
    credentials: "same-origin",
    ...options,
    headers: {
      ...(options.body ? { "Content-Type": "application/json" } : {}),
      "x-ottertrove-local": "1",
      ...(nativeToken && token !== nativeToken
        ? { "x-ottertrove-native": nativeToken }
        : {}),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      ...options.headers,
    },
  });
  if (!response.ok) {
    if (response.status === 401 && path !== "/auth/login")
      notifySessionExpired(revision);
    let message = `请求失败 (${response.status})`;
    try {
      const body = await response.json();
      message = body.error?.message || message;
    } catch {
      /* Non-JSON proxy error. */
    }
    throw new ApiError(message, response.status);
  }
  return response;
}
export async function request<T>(
  path: string,
  options: RequestInit = {},
): Promise<T> {
  return trackWait(async () => (await fetchResponse(path, options)).json() as Promise<T>);
}
export async function submit(body: JobRequest, key: string = newIntentKey()) {
  return request<{ job_id: string }>("/jobs", {
    method: "POST",
    headers: { "Idempotency-Key": key },
    body: JSON.stringify(body),
  });
}
export function text(value: unknown): string {
  return value == null
    ? ""
    : Array.isArray(value)
      ? value.map(text).join("、")
      : typeof value === "object"
        ? JSON.stringify(value)
        : String(value);
}
export function label(value: string) {
  return (
    (
      {
        queued: "等待中",
        running: "处理中",
        succeeded: "已完成",
        partially_completed: "部分完成",
        completed_with_warnings: "已完成，有警告",
        failed: "失败",
        needs_attention: "待核对",
        cancelled: "已取消",
        ok: "该次结果可用",
        not_found: "该样本未收录",
        network_error: "网络异常",
        client_upgrade_required: "需更新适配器",
        parse_error: "解析异常",
        blocked: "访问受限",
        geoblocked: "地区受限",
        challenge_required: "需要人机验证",
        authentication_required: "认证未通过",
        rate_limited: "请求受限",
        dependency_unavailable: "依赖缺失",
        circuit_open: "冷却中",
        unverified: "尚未观测",
        abandoned: "已作废",
        not_applicable: "标识类型不适用",
        deadline_exceeded: "超过截止时间",
        worker_error: "适配进程异常",
        draft: "未开始",
        confirmed: "已确认整理方式",
        executing: "执行中",
        completed: "已完成",
        scan: "扫描目录",
        index_library: "刷新媒体库",
        scrape: "刮削资料",
        rescrape_library: "重新刮削",
        preview_nfo_mappings: "预览 NFO 字段映射",
        apply_nfo_mappings: "更新 NFO 字段映射",
        organize: "整理文件",
        reset_organize: "重置整理",
        probe: "检测来源",
        unidentified: "待确认标识",
        needs_review: "分组需确认",
        unscraped: "待刮削",
        review: "待整理",
        organized: "已整理",
        not_scraped: "未刮削",
        scraped: "刮削完成",
        in_library: "已入库",
        preparing: "准备中",
        prepared: "已准备",
        publishing: "提交中",
        published: "目标已提交",
        deleting: "源删除中",
        done: "步骤完成",
        skipped: "已跳过",
      } as Record<string, string>
    )[value] || value
  );
}
export async function subscribe(
  signal: AbortSignal,
  changed: (kind: string) => void,
  state: (value: "connected" | "reconnecting") => void = () => {},
) {
  let cursor = "",
    attempt = 0;
  while (!signal.aborted) {
    const revision = sessionRevision;
    const connection = new AbortController();
    let idle: ReturnType<typeof setTimeout>;
    const heartbeat = () => {
      clearTimeout(idle);
      idle = setTimeout(() => connection.abort(), 45000);
    };
    const abort = () => connection.abort();
    signal.addEventListener("abort", abort, { once: true });
    heartbeat();
    try {
      const response = await fetch(baseUrl + "/api/v1/events", {
        signal: connection.signal,
        credentials: "same-origin",
        headers: {
          "x-ottertrove-local": "1",
          ...(nativeToken && token !== nativeToken
            ? { "x-ottertrove-native": nativeToken }
            : {}),
          ...(token ? { Authorization: `Bearer ${token}` } : {}),
          ...(cursor ? { "Last-Event-ID": cursor } : {}),
        },
      });
      if (response.status === 401) {
        if (!signal.aborted) notifySessionExpired(revision);
        return;
      }
      if (!response.ok || !response.body) throw new Error("事件连接失败");
      state("connected");
      changed("sync");
      attempt = 0;
      const reader = response.body.getReader(),
        decoder = new TextDecoder();
      let buffer = "";
      try {
        while (!signal.aborted) {
          const { done, value } = await reader.read();
          if (done) break;
          heartbeat();
          buffer += decoder
            .decode(value, { stream: true })
            .replace(/\r\n/g, "\n");
          const frames = buffer.split("\n\n");
          buffer = frames.pop() || "";
          if (buffer.length > 4 * 1024 * 1024) throw new Error("事件消息过大");
          for (const frame of frames) {
            const lines = frame.split("\n"),
              id = lines
                .find((line) => line.startsWith("id:"))
                ?.slice(3)
                .trim();
            if (id) {
              cursor = id;
              const event = lines
                .find((line) => line.startsWith("event:"))
                ?.slice(6)
                .trim();
              let kind = event || "change";
              if (event === "change") {
                try {
                  const payload = JSON.parse(
                    lines
                      .filter((line) => line.startsWith("data:"))
                      .map((line) => line.slice(5).trimStart())
                      .join("\n"),
                  );
                  if (typeof payload.kind === "string") kind = payload.kind;
                } catch {
                  /* Unknown frames invalidate all views. */
                }
              }
              changed(kind);
            }
          }
        }
      } finally {
        await reader.cancel();
      }
    } catch {
      if (signal.aborted) return;
    } finally {
      clearTimeout(idle!);
      signal.removeEventListener("abort", abort);
      connection.abort();
    }
    if (signal.aborted) return;
    state("reconnecting");
    await new Promise<void>((resolve) => {
      const finish = () => {
        clearTimeout(timer);
        signal.removeEventListener("abort", finish);
        resolve();
      };
      const timer = setTimeout(
        finish,
        Math.min(10000, 1000 * 2 ** Math.min(attempt++, 4)),
      );
      signal.addEventListener("abort", finish, { once: true });
    });
  }
}
