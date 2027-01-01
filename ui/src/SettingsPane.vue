<script setup lang="ts">
import ChipInput from "./components/ChipInput.vue";
import SearchField from "./components/SearchField.vue";
import AppSelect from "./components/AppSelect.vue";
import { startTransfer, transfers } from "./progress";
import { useToast } from "./toast";
const toast = useToast();
import { useSessionEnabled } from "./session";
const sessionEnabled = useSessionEnabled();
import { computed, nextTick, onBeforeUnmount, ref, toRaw, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  requestResponse,
  saveDesktopExport,
  prepareRestore,
  discardRestore,
  restoreDatabase,
  ApiError,
  type ExportKind,
  type RestoreSelection,
  type RestoreOutcome,
  type Settings,
  type UpdateCheck,
  type OutputRule,
} from "./api";
import { navigate } from "./navigation";
import {
  resolveSettingsSection,
  sectionGroups,
  sectionKeywords,
  sections,
} from "./settingsSections";
import { modeLabels } from "./domain";
import NfoSettings from "./features/NfoSettings.vue";
import SuffixSettingsPanel from "./features/SuffixSettingsPanel.vue";
import AccessSettings from "./AccessSettings.vue";
import ExternalSettings from "./features/ExternalSettings.vue";
import DirectorySettings from "./features/DirectorySettings.vue";
import OutputRules from "./features/OutputRules.vue";
import PlatformBadge from "./components/PlatformBadge.vue";
import AppIcon from "./components/AppIcon.vue";
import SettingsPanelHeader from "./components/SettingsPanelHeader.vue";
import TranslationCredential from "./components/TranslationCredential.vue";
type DraftSettings = Settings & { output_rules: OutputRule[] } & Required<
    Pick<Settings, "output" | "scanner" | "source_orders" | "source_options">
  >;
const props = withDefaults(
    defineProps<{ section?: string; desktop: boolean; local: boolean; version: string }>(),
    {
      section: "output",
    },
  ),
  emit = defineEmits<{
    dirty: [value: boolean];
    restoreFinished: [outcome: RestoreOutcome];
  }>(),
  cache = useQueryClient();
const sectionOptions = sections.map(({ id, title }) => ({
  value: id,
  label: title,
}));
const moviePlatforms = ["Plex", "Jellyfin", "Emby", "Kodi"] as const;
const compatibilityOptions = [
  {
    key: "video_named_nfo",
    platforms: ["Kodi"],
    title: "单文件电影使用视频同名 NFO",
    help: "覆盖 NFO 文件名模板。分盘沿用原模板。",
    needs: "nfo",
  },
  {
    key: "structured_ratings",
    platforms: ["Plex", "Kodi"],
    title: "写入结构化评分",
    help: "使用十分制评分块，并标记评分来源。",
    needs: "nfo",
  },
  {
    key: "identifier_in_title",
    platforms: moviePlatforms,
    title: "在显示标题中保留番号",
    help: "当 NFO 标题未包含番号时，将番号加在标题前。",
    needs: "nfo",
  },
  {
    key: "omit_default_country",
    platforms: moviePlatforms,
    title: "省略预设国家",
    help: "NFO 不再固定写入「日本」。",
    needs: "nfo",
  },
  {
    key: "omit_default_certification",
    platforms: moviePlatforms,
    title: "省略预设分级",
    help: "NFO 不再固定写入 NC-17，可能影响媒体服务器的家长控制。",
    needs: "nfo",
  },
  {
    key: "emby_extra_fanart",
    platforms: ["Emby"],
    title: "使用兼容的剧照文件名",
    help: "整理到输出目录时，剧照写入 extrafanart/fanart1.jpg 等文件。",
    needs: "extra_fanart",
  },
  {
    key: "multipart_nfo",
    platforms: ["Plex"],
    title: "为每个视频文件生成同名 NFO",
    help: "保留影片 NFO，并为每个视频文件写入相同内容，例如 ABC-123-CD2.nfo。",
    needs: "nfo",
  },
  {
    key: "multipart_poster",
    platforms: ["Plex"],
    title: "为每个视频文件复制同名海报",
    help: "复用同一张竖版封面，并按视频文件名写入，例如 ABC-123-CD2.jpg。",
    needs: "poster",
  },
  {
    key: "optimize_plex_multipart",
    platforms: ["Plex"],
    title: "为 Plex 优化分盘视频",
    help: "整理到输出目录时，视频与对应字幕使用「片名 - cd1」格式。原地整理保留原名。",
    needs: null,
  },
] as const;
const currentSection = computed(() => resolveSettingsSection(props.section));
const active = computed(() => currentSection.value.id);
const sectionQuery = ref("");
const matchingGroups = computed(() => {
  const term = sectionQuery.value.trim().toLowerCase();
  if (!term) return sectionGroups;
  return sectionGroups.map(group => ({
    ...group,
    sections: group.sections.filter(({ id, title }) =>
      [group.title, title, sectionKeywords[id], id].join(" ").toLowerCase().includes(term),
    ),
  })).filter(group => group.sections.length);
});
watch(active, () => { sectionQuery.value = ""; });
const outputFiles = [
  { key: "nfo", title: "NFO 元数据", note: "供媒体服务器读取。" },
  { key: "poster", title: "竖版封面", note: "依据候选与裁剪规则生成。" },
  { key: "fanart", title: "横版封面", note: "下载来源提供的封面。" },
  { key: "extra_fanart", title: "剧照", note: "输出可用预览图片。" },
  { key: "ai_crop", title: "AI 封面裁剪", note: "不可用时回退并记录原因。" },
] as const;
const query = useQuery({
  enabled: sessionEnabled,
  queryKey: ["settings"],
  queryFn: () => request<{ revision: number; settings: Settings }>("/settings"),
});
const settings = ref<DraftSettings>(),
  revision = ref(0),
  baseline = ref(""),
  dirty = ref(false),
  error = ref(""),
  busy = ref(""),
  conflict = ref(false);
const suffixEditor = ref<InstanceType<typeof SuffixSettingsPanel>>();
const testingProxy = ref(false),
  proxyError = ref(""),
  caError = ref(""),
  caPickerError = ref(""),
  pickingCa = ref(false);
let proxyRevision = 0;
watch(
  [
    () => settings.value?.proxy,
    () => settings.value?.disable_tls_verification,
    () => settings.value?.ca_bundle,
  ],
  () => {
    ++proxyRevision;
    proxyError.value = "";
  },
  { flush: "sync" },
);
watch(
  () => settings.value?.ca_bundle,
  () => {
    caError.value = "";
    caPickerError.value = "";
  },
);
async function pickCa() {
  const draft = settings.value;
  if (!draft || pickingCa.value) return;
  const previous = draft.ca_bundle;
  pickingCa.value = true;
  caPickerError.value = "";
  try {
    const path = props.desktop
      ? await (
          await import("@tauri-apps/api/core")
        ).invoke<string | null>("choose_ca_certificate")
      : await request<string | null>("/settings/pick-ca", { method: "POST" });
    if (path && settings.value === draft && draft.ca_bundle === previous)
      draft.ca_bundle = path;
  } catch (cause) {
    if (settings.value === draft)
      caPickerError.value =
        cause instanceof Error ? cause.message : String(cause);
  } finally {
    pickingCa.value = false;
  }
}
async function testProxy() {
  const proxy = settings.value?.proxy?.trim();
  if (!proxy || testingProxy.value) return;
  const version = proxyRevision;
  proxyError.value = "";
  testingProxy.value = true;
  try {
    const result = await request<{ ok: boolean; message: string }>(
      "/settings/test-proxy",
      {
        method: "POST",
        body: JSON.stringify({
          proxy,
          ca_bundle: settings.value?.ca_bundle,
          disable_tls_verification:
            settings.value?.disable_tls_verification ?? false,
        }),
      },
    );
    if (version !== proxyRevision) return;
    if (result.ok) toast.success(result.message);
    else proxyError.value = result.message;
  } catch (cause) {
    if (version === proxyRevision)
      proxyError.value =
        cause instanceof Error ? cause.message : "无法完成代理测试。";
  } finally {
    testingProxy.value = false;
  }
}
const chipFields = [
  {
    key: "extensions",
    label: "视频扩展名",
    help: ".strm 表示视频链接。",
  },
  {
    key: "ignored_directories",
    label: "忽略目录正则",
    help: "正则表达式中的逗号会保留。",
  },
  {
    key: "ignored_identifier_patterns",
    label: "忽略标识噪声正则",
    help: "保存时校验正则表达式。",
  },
] as const;
type ChipKey = (typeof chipFields)[number]["key"];
const emptyDrafts = () => ({
  extensions: "",
  ignored_directories: "",
  ignored_identifier_patterns: "",
});
const chipDrafts = ref(emptyDrafts()),
  chipErrors = ref(emptyDrafts()),
  editingChip = ref<Partial<Record<ChipKey, number>>>({});
function cancelChip(key: ChipKey) {
  delete editingChip.value[key];
  chipDrafts.value[key] = "";
  chipErrors.value[key] = "";
}
function editChip(key: ChipKey, index: number) {
  const item = settings.value?.scanner[key][index];
  if (item === undefined || !commitChip(key)) return;
  const position = settings.value!.scanner[key].indexOf(item);
  if (position < 0) return;
  editingChip.value[key] = position;
  chipDrafts.value[key] = item;
}
function removeChip(key: ChipKey, index: number) {
  const editing = editingChip.value[key];
  if (editing === index) cancelChip(key);
  else if (editing !== undefined && editing > index)
    editingChip.value[key] = editing - 1;
  settings.value!.scanner[key].splice(index, 1);
}

function commitChip(key: ChipKey) {
  if (!settings.value) return false;
  const raw = chipDrafts.value[key].trim();
  if (!raw) {
    cancelChip(key);
    return true;
  }
  const items = settings.value.scanner[key];
  const additions =
    key === "extensions"
      ? raw
          .split(/[\s,，]+/)
          .filter(Boolean)
          .map((s) => s.replace(/^\./, "").toLowerCase())
      : [raw];
  let reason = "";
  if (
    key === "extensions" &&
    (!additions.length || additions.some((s) => !/^[a-z0-9]{1,10}$/.test(s)))
  )
    reason = "扩展名只能包含 1–10 个英文字母或数字。";
  const nextItems = [...items];
  const edit = editingChip.value[key];
  if (edit === undefined) nextItems.push(...additions);
  else nextItems.splice(edit, 1, ...additions);
  const next = [...new Set(nextItems)];
  if (next.length > (key === "extensions" ? 64 : 100))
    reason = "条目数量超过上限。";
  chipErrors.value[key] = reason;
  if (reason) return false;
  settings.value.scanner[key] = next;
  cancelChip(key);
  return true;
}
const factors = { KB: 1024, MB: 1024 ** 2, GB: 1024 ** 3 } as const;
type SizeUnit = keyof typeof factors;
const sizeUnit = ref<SizeUnit>("MB"),
  sizeText = ref(""),
  sizeError = ref("");
function displaySize(bytes: number) {
  sizeText.value = String(bytes / factors[sizeUnit.value]);
}
function changeUnit(unit: SizeUnit) {
  if (!settings.value || sizeError.value) return;
  sizeUnit.value = unit;
  displaySize(settings.value.minimum_size);
}
function enterSize(value: string) {
  if (!settings.value) return;
  sizeText.value = value;
  const bytes = Number(value) * factors[sizeUnit.value];
  const rounded = Math.round(bytes);
  sizeError.value =
    !value.trim() || bytes < 0 || !Number.isSafeInteger(rounded)
      ? "请输入有效的非负大小。"
      : "";
  if (!sizeError.value) settings.value.minimum_size = rounded;
}
const externalEditor = ref<InstanceType<typeof ExternalSettings>>();
const externalDirty = ref(false), visitedExternal = ref(false);
const accessEditor = ref<InstanceType<typeof AccessSettings>>();
const accessDirty = ref(false),
  visitedAccess = ref(false);
watch(
  active,
  (val) => {
    if (val === "external") visitedExternal.value = true;
    if (val === "access") visitedAccess.value = true;
  },
  { immediate: true },
);
const settingsDirty = computed(
  () =>
    dirty.value ||
    !!sizeError.value ||
    chipFields.some(({ key }) => {
      const index = editingChip.value[key];
      const text = chipDrafts.value[key].trim();
      return (
        !!text &&
        text !==
          (index === undefined ? "" : settings.value?.scanner[key][index])
      );
    }),
);
const pending = computed(
  () => externalDirty.value || accessDirty.value || settingsDirty.value,
);
watch(pending, (value) => emit("dirty", value));
onBeforeUnmount(() => emit("dirty", false));
function hydrate(value = query.data.value) {
  if (!value) return;
  const next = structuredClone(toRaw(value.settings));
  if (
    !next.output ||
    !next.scanner ||
    !next.source_orders ||
    !next.source_options
  ) {
    error.value = "设置结构不完整，请检查核心服务与界面版本是否一致。";
    return;
  }
  sizeUnit.value =
    next.minimum_size >= factors.GB
      ? "GB"
      : next.minimum_size >= factors.MB || !next.minimum_size
        ? "MB"
        : "KB";
  displaySize(next.minimum_size);
  sizeError.value = "";
  editingChip.value = {};
  chipDrafts.value = emptyDrafts();
  chipErrors.value = emptyDrafts();
  next.output_rules ??= [];
  next.nfo_mappings ??= [];
  next.disable_tls_verification ??= false;
  baseline.value = JSON.stringify(next);
  settings.value = next as DraftSettings;
  revision.value = value.revision;
  dirty.value = false;
  conflict.value = false;
}
watch(
  [query.data, settingsDirty],
  ([value, editing]) => {
    if (!value || (settings.value && value.revision === revision.value)) return;
    if (editing) conflict.value = true;
    else hydrate(value);
  },
  { immediate: true },
);
watch(
  settings,
  (value) => {
    if (value) dirty.value = JSON.stringify(value) !== baseline.value;
  },
  { deep: true, flush: "sync" },
);
function discard() {
  accessEditor.value?.discard();
  externalEditor.value?.discard();
  hydrate();
  error.value = "";
  caError.value = "";
  caPickerError.value = "";
}
async function saveSettings(
  report?: (detail: string) => void,
): Promise<boolean> {
  if (busy.value) return false;
  const invalidChip = chipFields.find(({ key }) => !commitChip(key));
  if (sizeError.value || invalidChip) {
    const message = sizeError.value || chipErrors.value[invalidChip!.key];
    if (active.value !== "scanner") await navigate("/settings/scanner");
    report?.(message);
    return false;
  }
  if (!dirty.value) return true;
  const form = document.getElementById(
    "settings-form",
  ) as HTMLFormElement | null;
  if (form && !form.reportValidity()) return false;
  busy.value = "save";
  error.value = "";
  try {
    const result = await request<{ revision: number; settings: Settings }>(
      "/settings",
      {
        method: "PUT",
        body: JSON.stringify({
          revision: revision.value,
          settings: settings.value,
        }),
      },
    );
    dirty.value = false;
    cache.setQueryData(["settings"], result);
    hydrate(result);
    await cache.invalidateQueries();
    toast.success("设置已保存，新任务使用新配置；已提交任务保持原配置。");
    return true;
  } catch (cause) {
    if (cause instanceof ApiError && cause.status === 422) {
      if (active.value !== "network") await navigate("/settings/network");
      caError.value = cause.message;
      report?.(cause.message);
      busy.value = "";
      await nextTick();
      document.getElementById("network-ca")?.focus();
      return false;
    }
    if (
      cause instanceof ApiError &&
      cause.status === 400 &&
      suffixEditor.value?.showIssue(cause.message)
    )
      return false;
    if (cause instanceof ApiError && cause.status === 409) {
      conflict.value = true;
      await query.refetch();
      report?.("设置版本已变化，请继续编辑并核对冲突。");
    } else
      (report || toast.error)(
        "保存设置失败：" +
          (cause instanceof Error ? cause.message : String(cause)),
      );
    return false;
  } finally {
    busy.value = "";
  }
}
async function save(report?: (detail: string) => void) {
  if (!(await saveSettings(report))) return false;
  if (accessDirty.value && accessEditor.value) {
    if (active.value !== "access") await navigate("/settings/access");
    busy.value = "access";
    try {
      if (!(await accessEditor.value.save(report))) return false;
    } finally {
      busy.value = "";
    }
  }
  if (externalDirty.value && externalEditor.value) {
    if (active.value !== "external") await navigate("/settings/external");
    busy.value = "external";
    try {
      return await externalEditor.value.save(report);
    } finally {
      busy.value = "";
    }
  }
  return true;
}
defineExpose({ save, discard });
function lines(value: string) {
  return value
    .split("\n")
    .map((item) => item.trim())
    .filter(Boolean);
}
const variables = [
  "num",
  "title",
  "rawtitle",
  "actress",
  "score",
  "censor",
  "serial",
  "director",
  "producer",
  "publisher",
  "date",
  "year",
  "label",
  "genre",
];
const templates = [
  { key: "video" as const, title: "视频文件名", optional: true },
  { key: "nfo" as const, title: "NFO 文件名", optional: false },
  { key: "poster" as const, title: "竖版封面文件名", optional: false },
  { key: "fanart" as const, title: "横版封面文件名", optional: false },
  { key: "nfo_title" as const, title: "NFO 内标题", optional: true },
];
const target = ref("naming");
function insertVariable(variable: string) {
  if (!settings.value) return;
  const input = document.getElementById(
    "template-" + target.value,
  ) as HTMLInputElement | null;
  if (!input) return;
  const start = input.selectionStart ?? input.value.length,
    end = input.selectionEnd ?? start;
  const value =
    input.value.slice(0, start) + "{" + variable + "}" + input.value.slice(end);
  if (target.value === "naming") settings.value.naming = value;
  else
    (settings.value.output as unknown as Record<string, unknown>)[
      target.value
    ] = value;
  input.focus();
  requestAnimationFrame(() =>
    input.setSelectionRange(
      start + variable.length + 2,
      start + variable.length + 2,
    ),
  );
}
function setTemplate(key: string, value: string) {
  if (!settings.value) return;
  (settings.value.output as unknown as Record<string, unknown>)[key] =
    value || (["video", "nfo_title"].includes(key) ? null : "");
}
function translate(enabled: boolean) {
  if (!settings.value) return;
  settings.value.translation = enabled
    ? {
        engine: "openai",
        endpoint: "http://127.0.0.1:11434/v1",
        model: "",
        language: "zh_CN",
        fields: ["title", "plot"],
        proxy: null,
        app_id: null,
        region: null,
        protected_terms: [],
        timeout_seconds: 120,
      }
    : null;
}
function translationField(field: string, enabled: boolean) {
  const value = settings.value?.translation;
  if (!value) return;
  const current = value.fields || ["title", "plot"];
  value.fields = enabled
    ? [...new Set([...current, field])]
    : current.filter((item) => item !== field);
}
const desktop = "__TAURI_INTERNALS__" in window;
const exportFiles = {
  backup: {
    label: "备份数据库",
    saved: "数据库备份已保存",
    filename: "ottertrove-backup.sqlite3",
    mime: "application/vnd.sqlite3",
    extension: ".sqlite3",
    path: "/backup/download",
    method: "POST",
  },
  diagnostics: {
    label: "导出诊断",
    saved: "诊断 JSON 已保存",
    filename: "ottertrove-diagnostics.json",
    mime: "application/json",
    extension: ".json",
    path: "/diagnostics",
    method: "GET",
  },
} satisfies Record<ExportKind, object>;
const downloadDialog = ref<HTMLDialogElement>(),
  pendingDownload = ref<ExportKind>();
const restoreDialog = ref<HTMLDialogElement>(),
  restoreSelection = ref<RestoreSelection>(),
  restoreError = ref("");
const browser = window as Window & {
  showSaveFilePicker?: (options: {
    suggestedName: string;
    types: { accept: Record<string, string[]> }[];
  }) => Promise<{ createWritable(): Promise<WritableStream<Uint8Array>> }>;
};
type SignedUpdate = {
  configured: boolean;
  version?: string;
  body?: string;
};
const update = ref<UpdateCheck>();
const signedUpdate = ref<SignedUpdate>();
const updateError = ref("");
const signedError = ref(false);
async function act(name: string, label: string, action: (transfer: ReturnType<typeof startTransfer>) => Promise<void>) {
  if(transfers.has(name)) return;
  busy.value = name;
  error.value = "";
  const transfer=startTransfer(name,label);
  try {
    await action(transfer);
  } catch (cause) {
    toast.failed(label, cause);
  } finally {
    transfer.finish();
    busy.value = "";
  }
}
function askDownload(kind: ExportKind) {
  pendingDownload.value = kind;
  downloadDialog.value?.showModal();
}
async function saveExport(kind: ExportKind) {
  if (busy.value) return;
  if (!desktop && !browser.showSaveFilePicker) {
    askDownload(kind);
    return;
  }
  const file = exportFiles[kind];
  await act(kind, file.label, async (transfer) => {
    if (desktop) {
      if (!(await saveDesktopExport(kind,await transfer.channel()))) return;
    } else {
      let destination;
      try {
        destination = await browser.showSaveFilePicker!({
          suggestedName: file.filename,
          types: [{ accept: { [file.mime]: [file.extension] } }],
        });
      } catch (cause) {
        if (cause instanceof DOMException && cause.name === "AbortError")
          return;
        if (cause instanceof DOMException && cause.name === "SecurityError") {
          askDownload(kind);
          return;
        }
        throw cause;
      }
      const body=transfer.stream(await requestResponse(file.path, { method:file.method }));
      const writable = await destination
        .createWritable()
        .catch(async (cause: unknown) => {
          await body.cancel().catch(() => {});
          throw cause;
        });
      await body.pipeTo(writable);
    }
    toast.success(file.saved);
  });
}
async function downloadExport() {
  const kind = pendingDownload.value;
  if (!kind || busy.value) return;
  downloadDialog.value?.close();
  const file = exportFiles[kind];
  await act(kind, file.label, async (transfer) => {
    const response = await requestResponse(file.path, { method: file.method });
    const url = URL.createObjectURL(await new Response(transfer.stream(response),{headers:{"Content-Type":file.mime}}).blob());
    const link = document.createElement("a");
    link.href = url;
    link.download = file.filename;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    toast.info("文件已交给浏览器下载。");
  });
}
async function chooseRestore() {
  if (busy.value || pending.value) return;
  restoreError.value = "";
  busy.value = "restore-picker";
  try {
    const selection = await prepareRestore();
    if (!selection) return;
    restoreSelection.value = selection;
    restoreDialog.value?.showModal();
  } catch (cause) {
    restoreError.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = "";
  }
}
function cancelRestore() {
  if (busy.value === "restoring") return;
  const selection = restoreSelection.value;
  restoreSelection.value = undefined;
  restoreDialog.value?.close();
  if (selection) void discardRestore(selection.id).catch(() => {});
}
async function confirmRestore() {
  const selection = restoreSelection.value;
  if (!selection || busy.value || pending.value) return;
  busy.value = "restoring";
  restoreError.value = "";
  try {
    const outcome = await restoreDatabase(selection.id);
    restoreSelection.value = undefined;
    restoreDialog.value?.close();
    emit("restoreFinished", outcome);
  } catch (cause) {
    restoreError.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = "";
    if (restoreSelection.value) cancelRestore();
  }
}
async function checkSignedUpdate() {
  if (!desktop) return;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<SignedUpdate>("check_update");
}
async function checkUpdate() {
  if (busy.value) return;
  busy.value = "update";
  update.value = signedUpdate.value = undefined;
  updateError.value = "";
  signedError.value = false;
  try {
    const [github, signed] = await Promise.allSettled([
      request<UpdateCheck>("/updates/check", { method: "POST" }),
      checkSignedUpdate(),
    ]);
    if (github.status === "fulfilled") update.value = github.value;
    else updateError.value = github.reason instanceof ApiError
      ? github.reason.message
      : "无法检查 GitHub 更新，请重试。";
    if (signed.status === "fulfilled") signedUpdate.value = signed.value;
    else signedError.value = true;
  } finally {
    busy.value = "";
  }
}
async function openRelease(event: MouseEvent, tag: string) {
  if (!desktop) return;
  event.preventDefault();
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("open_release", { tag });
  } catch (cause) {
    toast.failed("打开 GitHub 发布页", cause);
  }
}
async function installUpdate() {
  const version = signedUpdate.value?.version;
  if (!version) return;
  await act("install", "下载并安装更新", async (transfer) => {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("install_update", { version, progress: await transfer.channel() });
  });
}
</script>
<template>
  <section
    class="settings-page"
    @keydown.ctrl.s.prevent="!$event.isComposing && save()"
  >
    <div class="page-heading settings-page-heading">
      <h1>工作空间设置</h1>
      <span v-if="revision" class="settings-revision"
        >配置版本 {{ revision }}</span
      >
    </div>
    <div
      v-if="error || query.error.value"
      class="feedback error settings-load-error"
    >
      <span role="alert">{{ error || query.error.value?.message }}</span>
      <button v-if="query.error.value" type="button" @click="query.refetch()">
        重新读取
      </button>
    </div>
    <div v-if="conflict" class="feedback warning">
      <span>服务端设置已变化，本地草稿保留。请核对后重新加载最新配置。</span
      ><button @click="hydrate()">放弃整理设置修改并重新加载</button>
    </div>
    <div
      v-if="query.isPending.value"
      class="skeleton-list"
      aria-label="正在读取配置"
      role="status"
    >
      <div v-for="n in 5" :key="n" />
    </div>
    <div v-if="settings" class="settings-layout">
      <nav class="settings-nav" aria-label="设置分区">
        <SearchField v-model="sectionQuery" label="查找设置" />
        <p v-if="!matchingGroups.length" role="status" class="muted">没有匹配的设置</p>
        <div
          v-for="group in matchingGroups"
          :key="group.title"
          class="settings-nav-group"
        >
          <p>{{ group.title }}</p>
          <a
            v-for="item in group.sections"
            :key="item.id"
            :href="`#/settings/${item.id}`"
            :aria-current="active === item.id ? 'page' : undefined"
            @click.prevent="sectionQuery = ''; navigate(`/settings/${item.id}`)"
          >
            <AppIcon :name="item.icon" />{{ item.title }}
          </a>
        </div>
      </nav>
      <div class="settings-nav-select">
        <AppSelect
          label="设置分区"
          :model-value="active"
          :options="sectionOptions"
          @update:model-value="navigate(`/settings/${$event}`)"
        />
      </div>
      <div class="settings-main">
        <div class="settings-body">
          <AccessSettings
            v-if="visitedAccess"
            :active="active === 'access'"
            ref="accessEditor"
            @dirty="accessDirty = $event"
            @submit="save()"
          />
          <ExternalSettings
            v-if="visitedExternal"
            :active="active === 'external'"
            :desktop="desktop"
            ref="externalEditor"
            @dirty="externalDirty = $event"
            @submit="save()"
          />
          <DirectorySettings
            v-if="active === 'libraries' || active === 'work-directories'"
            :key="active"
            :media="active === 'libraries'"
            :desktop="desktop"
            :local="local"
          />
          <form
            v-else-if="active !== 'access' && active !== 'external'"
            id="settings-form"
            class="settings-content"
            @submit.prevent="save()"
          >
            <SettingsPanelHeader
              v-if="active !== 'output-rules'"
              :title="currentSection.title"
              :icon="currentSection.icon"
            />
            <fieldset
              :disabled="!!busy"
              class="settings-fields settings-section-fields"
            >
              <OutputRules
                v-if="active === 'output-rules'"
                v-model="settings.output_rules"
                :desktop="desktop"
                :local="local"
              />
              <NfoSettings v-else-if="active === 'nfo-mappings'" v-model="settings.nfo_mappings" :dirty="pending" />
              <template v-else-if="active === 'scanner'">
                <template v-for="field in chipFields" :key="field.key">
                  <h3
                    v-if="field.key === 'extensions'"
                    class="settings-group-title"
                  >
                    扫描范围
                  </h3>
                  <h3
                    v-else-if="field.key === 'ignored_directories'"
                    class="settings-group-title scanner-filter-title"
                  >
                    识别过滤
                  </h3>
                  <ChipInput
                    :label="field.label"
                    :help="field.help"
                    :items="settings.scanner[field.key]"
                    :draft="chipDrafts[field.key]"
                    :error="chipErrors[field.key]"
                    @update:draft="
                      chipDrafts[field.key] = $event;
                      chipErrors[field.key] = '';
                    "
                    @commit="commitChip(field.key)"
                    :editing="editingChip[field.key]"
                    @edit="editChip(field.key, $event)"
                    @cancel="cancelChip(field.key)"
                    @remove="removeChip(field.key, $event)"
                  />
                  <div
                    v-if="field.key === 'extensions'"
                    class="size-field settings-field"
                  >
                    <label for="minimum-size">最小影片大小</label>
                    <div class="size-controls">
                      <input
                        id="minimum-size"
                        type="number"
                        inputmode="decimal"
                        step="any"
                        min="0"
                        required
                        :value="sizeText"
                        @input="
                          enterSize(($event.target as HTMLInputElement).value)
                        "
                        :aria-invalid="!!sizeError"
                        aria-describedby="size-help"
                      />
                      <AppSelect
                        label="影片大小单位"
                        :model-value="sizeUnit"
                        :options="
                          [
                            { value: 'KB', label: 'KB' },
                            { value: 'MB', label: 'MB' },
                            { value: 'GB', label: 'GB' },
                          ] as const
                        "
                        @update:model-value="changeUnit"
                        :disabled="!!sizeError"
                      />
                    </div>
                    <small id="size-help" class="muted">{{
                      sizeError ||
                      "分片关联后按实际大小过滤。1 KB = 1024 字节，切换单位会保留实际大小。"
                    }}</small>
                  </div>
                </template>
                <div class="settings-option-list">
                  <label class="settings-option">
                    <strong>跳过已有 NFO 的目录</strong>
                    <input
                      v-model="settings.scanner.skip_existing_nfo"
                      type="checkbox"
                    />
                  </label>
                </div>
              </template>
              <template v-else-if="active === 'suffix'">
                <SuffixSettingsPanel
                  ref="suffixEditor"
                  v-if="settings.suffix"
                  v-model="settings.suffix"
                  :ignored="settings.scanner.ignored_identifier_patterns"
                  :nfo="settings.nfo"
                />
                <p v-else class="settings-note" role="alert">
                  <AppIcon
                    name="warning"
                  />当前引擎不支持后缀识别，请更新核心服务。
                </p>
              </template>
              <template v-else-if="active === 'output'">
                <section class="settings-group">
                  <h3 class="settings-group-title">整理与路径</h3>
                  <label
                    >整理方式<AppSelect
                      v-model="settings.mode"
                      label="整理方式"
                      :options="
                        Object.entries(modeLabels).map(([value, label]) => ({
                          value,
                          label,
                        }))
                      "
                    /><small
                      >移动会在目标核对后删除源；硬链接要求兼容的文件系统。</small
                    ></label
                  ><label
                    >目录与基础命名模板<input
                      id="template-naming"
                      v-model="settings.naming"
                      required
                      @focus="target = 'naming'"
                    /><small
                      >目录层次可用 /
                      分隔；实际路径与截短结果在整理计划中核对。</small
                    ></label
                  >
                  <div class="settings-option-list">
                    <label class="settings-option">
                      <span class="settings-option-copy">
                        <strong id="skip-source-verification-label">跳过源文件校验</strong>
                        <small id="skip-source-verification-help"
                          >整理时使用当前源文件，不检查它是否与扫描时一致。</small
                        >
                      </span>
                      <input
                        v-model="settings.skip_source_verification"
                        type="checkbox"
                        aria-labelledby="skip-source-verification-label"
                        aria-describedby="skip-source-verification-help"
                      />
                    </label>
                  </div>
                  <div class="variable-picker" aria-label="插入命名变量">
                    <span class="muted small">插入到最近编辑的模板</span
                    ><button
                      v-for="variable in variables"
                      :key="variable"
                      type="button"
                      class="variable-chip mono"
                      @click="insertVariable(variable)"
                    >
                      {{ "{" + variable + "}" }}
                    </button>
                  </div>
                  <details class="settings-details">
                    <summary>
                      各类输出名称与路径上限<AppIcon name="chevron-down" />
                    </summary>
                    <div class="settings-group">
                      <label v-for="item in templates" :key="item.key"
                        >{{ item.title
                        }}<input
                          :id="`template-${item.key}`"
                          :value="settings.output[item.key] || ''"
                          :required="!item.optional"
                          :placeholder="
                            item.optional ? '留空时使用默认规则' : ''
                          "
                          @focus="target = item.key"
                          @input="
                            setTemplate(
                              item.key,
                              ($event.target as HTMLInputElement).value,
                            )
                          "
                      /></label>
                      <div class="settings-control-grid">
                        <label
                          >路径字符上限<input
                            v-model.number="settings.output.max_path_characters"
                            type="number"
                            min="1"
                            required /></label
                        ><label
                          >路径字节上限<input
                            v-model.number="settings.output.max_path_bytes"
                            type="number"
                            min="1"
                            required
                        /></label>
                      </div>
                      <label
                        >文件名中最多保留演员数量<input
                          v-model.number="settings.output.max_actors"
                          type="number"
                          min="1"
                          max="1000"
                          required
                      /></label>
                    </div>
                  </details>
                </section>
                <section class="settings-group">
                  <h3 class="settings-group-title">生成的文件</h3>
                  <div class="settings-option-list">
                    <label
                      v-for="item in outputFiles"
                      :key="item.key"
                      class="settings-option"
                    >
                      <span class="settings-option-copy">
                        <strong :id="'output-' + item.key + '-label'">{{
                          item.title
                        }}</strong>
                        <small :id="'output-' + item.key + '-help'">{{
                          item.note
                        }}</small>
                      </span>
                      <input
                        v-model="settings[item.key]"
                        type="checkbox"
                        :aria-labelledby="'output-' + item.key + '-label'"
                        :aria-describedby="'output-' + item.key + '-help'"
                      />
                    </label>
                    <label class="settings-option">
                      <span class="settings-option-copy">
                        <strong id="art-required-label">必须生成图片</strong>
                        <small id="art-required-help"
                          >图片生成失败时，整理不会标记为成功。</small
                        >
                      </span>
                      <input
                        v-model="settings.output.art_required"
                        type="checkbox"
                        aria-labelledby="art-required-label"
                        aria-describedby="art-required-help"
                      />
                    </label>
                  </div>
                  <details class="settings-details">
                    <summary>
                      缺省值、分类与自定义标签<AppIcon name="chevron-down" />
                    </summary>
                    <div class="settings-group">
                      <label
                        v-for="(_, key) in settings.output.defaults"
                        :key="key"
                        >缺失 {{ key }} 时使用<input
                          v-model="settings.output.defaults[key]" /></label
                      ><label
                        >附加分类<textarea
                          :value="settings.output.custom_genres.join('\n')"
                          @input="
                            settings.output.custom_genres = lines(
                              ($event.target as HTMLTextAreaElement).value,
                            )
                          "
                        /></label
                      ><label
                        >附加标签<textarea
                          :value="settings.output.custom_tags.join('\n')"
                          @input="
                            settings.output.custom_tags = lines(
                              ($event.target as HTMLTextAreaElement).value,
                            )
                          "
                        />
                      </label>
                    </div>
                  </details>
                </section>
              </template>
              <template v-else-if="active === 'compatibility'">
                <div class="settings-note">
                  <AppIcon name="monitor" />
                  <p>
                    改动用于新生成的整理计划。Plex 1.43.1 及以上可用 Plex NFO
                    Movie 读取单文件电影的 NFO。
                  </p>
                </div>
                <div class="settings-option-list">
                  <label
                    v-for="item in compatibilityOptions"
                    :key="item.key"
                    class="settings-option"
                  >
                    <span class="settings-option-copy">
                      <span class="compatibility-heading">
                        <strong :id="item.key + '-label'">{{
                          item.title
                        }}</strong>
                        <span
                          class="platform-list"
                          :id="item.key + '-platforms'"
                        >
                          <span class="platform-prefix">面向平台</span>
                          <PlatformBadge
                            v-for="platform in item.platforms"
                            :key="platform"
                            :platform="platform"
                          />
                        </span>
                      </span>
                      <small :id="item.key + '-help'">
                        {{ item.help }}
                        <span
                          v-if="item.needs && !settings[item.needs]"
                          class="compatibility-dependency"
                        >
                          {{
                            item.needs === "nfo"
                              ? "当前未启用 NFO 输出。"
                              : item.needs === "poster"
                                ? "当前未启用竖版封面输出。"
                                : "当前未启用剧照输出。"
                          }}
                        </span>
                      </small>
                    </span>
                    <input
                      type="checkbox"
                      v-model="settings.output[item.key]"
                      :aria-labelledby="item.key + '-label'"
                      :aria-describedby="`${item.key}-platforms ${item.key}-help`"
                    />
                  </label>
                </div>
              </template>
              <template v-else-if="active === 'network'">
                <section class="settings-group">
                  <h3 class="settings-group-title">任务调度</h3>
                  <div class="settings-control-grid">
                    <label>
                      全局任务并发数
                      <input
                        v-model.number="settings.concurrency"
                        type="number"
                        min="1"
                        max="8"
                        required
                      />
                    </label>
                    <label>
                      单次来源超时（秒）
                      <input
                        v-model.number="settings.timeout_seconds"
                        type="number"
                        min="1"
                        max="180"
                        required
                      />
                    </label>
                    <label>
                      网络失败重试次数
                      <input
                        v-model.number="settings.retries"
                        type="number"
                        min="0"
                        max="5"
                        required
                      />
                    </label>
                  </div>
                  <p class="settings-help">
                    每个来源同时处理 1 个请求，所有来源合计最多同时处理 4
                    个请求。
                  </p>
                </section>
                <section class="settings-group">
                  <h3 class="settings-group-title">代理与连接</h3>
                  <div class="settings-field">
                    <label for="network-proxy">网络代理</label>
                    <div class="proxy-test-row">
                      <input
                        id="network-proxy"
                        :aria-describedby="
                          proxyError ? 'proxy-help proxy-error' : 'proxy-help'
                        "
                        :value="settings.proxy || ''"
                        placeholder="http://127.0.0.1:7890"
                        @input="
                          settings.proxy =
                            ($event.target as HTMLInputElement).value || null
                        "
                      />
                      <button
                        type="button"
                        :disabled="testingProxy || !settings.proxy?.trim()"
                        @click="testProxy"
                      >
                        {{ testingProxy ? "正在测试…" : "测试代理" }}
                      </button>
                    </div>
                    <small id="proxy-help" class="settings-help"
                      >留空直连。测试按当前设置访问
                      www.gstatic.com，不会保存。</small
                    >
                    <p
                      v-if="proxyError"
                      id="proxy-error"
                      class="feedback error"
                      role="alert"
                    >
                      {{ proxyError }}
                    </p>
                  </div>
                  <div class="settings-field">
                    <label for="network-ca">自定义 CA 证书</label>
                    <div class="proxy-test-row">
                      <input
                        id="network-ca"
                        :value="settings.ca_bundle || ''"
                        :aria-describedby="
                          caError || caPickerError
                            ? 'network-ca-help network-ca-error'
                            : 'network-ca-help'
                        "
                        :aria-invalid="caError ? 'true' : undefined"
                        spellcheck="false"
                        @input="
                          settings.ca_bundle =
                            ($event.target as HTMLInputElement).value || null
                        "
                      />
                      <button
                        v-if="desktop || local"
                        type="button"
                        :disabled="pickingCa"
                        @click="pickCa"
                      >
                        {{ pickingCa ? "等待选择…" : "选择证书文件…" }}
                      </button>
                    </div>
                    <small id="network-ca-help" class="settings-help">
                      {{
                        settings.disable_tls_verification
                          ? "重新开启证书校验后才会使用此证书。"
                          : "填写核心服务可读取的 PEM 证书文件绝对路径。留空使用默认信任库。"
                      }}
                    </small>
                    <p
                      v-if="caError || caPickerError"
                      id="network-ca-error"
                      class="feedback error"
                      role="alert"
                    >
                      {{ caError || caPickerError }}
                    </p>
                  </div>
                  <div class="settings-option-list">
                    <label class="settings-option">
                      <strong id="tls-option-label">关闭 HTTPS 证书校验</strong>
                      <input
                        v-model="settings.disable_tls_verification"
                        type="checkbox"
                        aria-labelledby="tls-option-label"
                        :aria-describedby="
                          settings.disable_tls_verification
                            ? 'https-verification-warning'
                            : undefined
                        "
                      />
                    </label>
                  </div>
                  <p
                    v-if="settings.disable_tls_verification"
                    id="https-verification-warning"
                    class="settings-note warning"
                  >
                    <AppIcon
                      name="warning"
                    />关闭后，登录凭据和请求内容可能被截获。仅在可信网络中临时使用。
                  </p>
                </section>
              </template>
              <template v-else-if="active === 'translation'">
                <div class="settings-option-list">
                  <label class="settings-option">
                    <span class="settings-option-copy">
                      <strong id="translation-label">启用翻译</strong>
                      <small id="translation-help"
                        >保留原文，在媒体审阅中逐字段采用译文。</small
                      >
                    </span>
                    <input
                      type="checkbox"
                      :checked="!!settings.translation"
                      aria-labelledby="translation-label"
                      aria-describedby="translation-help"
                      @change="
                        translate(($event.target as HTMLInputElement).checked)
                      "
                    />
                  </label>
                </div>
                <template v-if="settings.translation">
                  <section class="settings-group">
                    <h3 class="settings-group-title">翻译服务</h3>
                    <div class="settings-control-grid">
                      <label>
                        翻译引擎
                        <AppSelect
                          v-model="settings.translation.engine"
                          label="翻译引擎"
                          :options="[
                            { value: 'google', label: 'Google 网页' },
                            { value: 'baidu', label: '百度' },
                            { value: 'azure', label: 'Bing / Azure' },
                            { value: 'claude', label: 'Claude 原生' },
                            { value: 'openai', label: 'OpenAI 兼容' },
                          ]"
                        />
                      </label>
                      <label>
                        目标语种
                        <AppSelect
                          v-model="settings.translation.language"
                          label="目标语种"
                          :options="[
                            { value: 'zh_CN', label: '简体中文' },
                            { value: 'zh_TW', label: '繁體中文' },
                            { value: 'en', label: 'English' },
                            { value: 'ja', label: '日本語' },
                          ]"
                        />
                      </label>
                      <label
                        v-if="
                          ['claude', 'openai', 'azure'].includes(
                            settings.translation.engine || 'openai',
                          )
                        "
                        class="settings-control-wide"
                      >
                        接口地址<input
                          v-model="settings.translation.endpoint"
                          required
                        />
                      </label>
                      <label
                        v-if="
                          ['claude', 'openai'].includes(
                            settings.translation.engine || 'openai',
                          )
                        "
                      >
                        模型<input
                          v-model="settings.translation.model"
                          required
                          placeholder="服务实际提供的模型名称"
                        />
                      </label>
                      <label v-if="settings.translation.engine === 'baidu'">
                        百度 APP ID<input
                          v-model="settings.translation.app_id"
                        />
                      </label>
                      <label v-if="settings.translation.engine === 'azure'">
                        Azure 区域<input
                          v-model="settings.translation.region"
                        />
                      </label>
                    </div>
                    <TranslationCredential
                      v-if="settings.translation.engine !== 'google'"
                      :key="settings.translation.engine || 'openai'"
                      :engine="settings.translation.engine || 'openai'"
                    />
                  </section>
                  <section class="settings-group">
                    <h3 class="settings-group-title">连接与翻译字段</h3>
                    <div class="settings-control-grid">
                      <label>
                        翻译专用代理
                        <input
                          :value="settings.translation.proxy || ''"
                          placeholder="留空直连，不继承来源代理"
                          @input="
                            settings.translation.proxy =
                              ($event.target as HTMLInputElement).value || null
                          "
                        />
                      </label>
                      <label>
                        翻译超时（秒）
                        <input
                          v-model.number="settings.translation.timeout_seconds"
                          type="number"
                          min="1"
                          max="180"
                          required
                        />
                      </label>
                    </div>
                    <div class="settings-option-list">
                      <label class="settings-option">
                        <strong>翻译标题</strong>
                        <input
                          type="checkbox"
                          :checked="
                            settings.translation.fields?.includes('title') ??
                            true
                          "
                          @change="
                            translationField(
                              'title',
                              ($event.target as HTMLInputElement).checked,
                            )
                          "
                        />
                      </label>
                      <label class="settings-option">
                        <strong>翻译简介</strong>
                        <input
                          type="checkbox"
                          :checked="
                            settings.translation.fields?.includes('plot') ??
                            true
                          "
                          @change="
                            translationField(
                              'plot',
                              ($event.target as HTMLInputElement).checked,
                            )
                          "
                        />
                      </label>
                    </div>
                    <label>
                      需保护的专名
                      <textarea
                        :value="
                          settings.translation.protected_terms?.join('\n') || ''
                        "
                        rows="4"
                        @input="
                          settings.translation.protected_terms = lines(
                            ($event.target as HTMLTextAreaElement).value,
                          )
                        "
                      />
                      <small>每行一个。</small>
                    </label>
                  </section>
                </template>
              </template>
              <template v-else>
                <div class="settings-system-list">
                  <article class="settings-system-row">
                    <div class="settings-system-copy">
                      <h3 class="settings-group-title">软件更新</h3>
                      <p class="settings-help">
                        当前版本 {{ version }} · GitHub Releases
                      </p>
                    </div>
                    <button
                      type="button"
                      :disabled="!!busy"
                      @click="checkUpdate"
                    >
                      {{ busy === "update" ? "正在检查…" : "检查更新" }}
                    </button>
                    <div v-if="update || updateError" class="settings-system-detail" role="status">
                      <p v-if="updateError" class="feedback error">{{ updateError }}</p>
                      <template v-else-if="update?.latest?.update_available">
                        <strong>发现新版本 {{ update.latest.version }}</strong>
                        <a
                          class="release-link"
                          :href="update.latest.url"
                          target="_blank"
                          rel="noopener noreferrer"
                          @click="openRelease($event, update.latest.tag)"
                        >在 GitHub 查看发布说明和下载</a>
                        <p v-if="!desktop" class="settings-help">
                          请在服务器上升级。重建容器前请保留数据目录、独立密钥和媒体挂载。
                        </p>
                      </template>
                      <p v-else-if="!update?.latest" class="settings-help">GitHub 暂无适用的发布版本。</p>
                      <p v-else-if="!signedUpdate?.version" class="settings-help">GitHub 暂无更新版本。</p>
                      <p v-if="signedError" class="settings-help">签名更新服务不可用，请稍后重试。</p>
                      <p v-else-if="signedUpdate && !signedUpdate.configured" class="settings-help">
                        此构建未配置自动更新。
                      </p>
                      <template v-if="signedUpdate?.version">
                        <pre v-if="signedUpdate.body">{{ signedUpdate.body }}</pre>
                        <p class="settings-help">
                          安装前将校验签名、暂停领取任务，等待任务结束并备份数据库。
                        </p>
                        <button type="button" class="primary" :disabled="!!busy" @click="installUpdate">
                          下载并安装 {{ signedUpdate.version }}
                        </button>
                      </template>
                    </div>
                  </article>
                  <article class="settings-system-row">
                    <div class="settings-system-copy">
                      <h3 class="settings-group-title">数据库备份</h3>
                      <p class="settings-help">
                        包含任务、设置、审阅与文件操作日志。媒体文件和独立密钥需单独保管。
                      </p>
                    </div>
                    <button
                      type="button"
                      :disabled="!!busy"
                      @click="saveExport('backup')"
                    >
                      {{ busy === "backup" ? "正在处理…" : "创建数据库备份" }}
                    </button>
                  </article>
                  <article v-if="desktop" class="settings-system-row">
                    <div class="settings-system-copy">
                      <h3 class="settings-group-title">恢复数据库</h3>
                      <p class="settings-help">
                        从备份恢复媒体库记录、任务、设置和登录配置。
                      </p>
                      <p
                        v-if="pending"
                        id="restore-draft-help"
                        class="settings-help"
                      >
                        请先保存或放弃未保存的设置。
                      </p>
                    </div>
                    <button
                      type="button"
                      :disabled="!!busy || pending"
                      :aria-describedby="
                        pending ? 'restore-draft-help' : undefined
                      "
                      @click="chooseRestore"
                    >
                      {{
                        busy === "restore-picker"
                          ? "正在选择与校验…"
                          : "恢复数据库"
                      }}
                    </button>
                    <p
                      v-if="restoreError"
                      class="feedback error settings-system-detail"
                      role="alert"
                    >
                      {{ restoreError }}
                    </p>
                  </article>
                  <article class="settings-system-row">
                    <div class="settings-system-copy">
                      <h3 class="settings-group-title">导出诊断</h3>
                      <p class="settings-help">
                        仅包含版本、平台与任务状态汇总。诊断文件不含媒体标题、路径或凭据。
                      </p>
                    </div>
                    <button
                      type="button"
                      :disabled="!!busy"
                      @click="saveExport('diagnostics')"
                    >
                      {{
                        busy === "diagnostics" ? "正在处理…" : "导出诊断 JSON"
                      }}
                    </button>
                  </article>
                </div>
                <details v-if="!desktop" class="settings-details">
                  <summary>
                    在服务器上恢复数据库<AppIcon name="chevron-down" />
                  </summary>
                  <div class="settings-group settings-help">
                    <p>
                      先停止服务，再运行
                      <code>ottertrove-engine restore</code
                      >。恢复后请核对实际媒体文件。
                    </p>
                  </div>
                </details>
              </template>
            </fieldset>
          </form>
        </div>
        <div v-if="pending" class="settings-save-bar">
          <p class="settings-save-status" role="status">
            {{ externalDirty ? "外部应用有未保存修改" : accessDirty ? "登录设置有未保存修改" : "有未保存的修改" }}
          </p>
          <div class="settings-save-actions">
            <button type="button" :disabled="!!busy" @click="discard">
              放弃修改
            </button>
            <button
              type="button"
              class="primary"
              :disabled="!!busy"
              @click="save()"
            >
              {{ busy ? "正在保存…" : "保存设置" }}
            </button>
          </div>
        </div>
      </div>
    </div>
    <dialog
      ref="downloadDialog"
      class="confirm-dialog"
      aria-labelledby="export-download-title"
      @close="pendingDownload = undefined"
    >
      <h2 id="export-download-title">
        下载{{ pendingDownload === "backup" ? "数据库备份" : "诊断 JSON" }}
      </h2>
      <p>
        保存位置由浏览器的下载设置决定。要选择位置，请先开启「下载前询问保存位置」。
      </p>
      <div class="dialog-actions">
        <button type="button" autofocus @click="downloadDialog?.close()">
          取消
        </button>
        <button type="button" class="primary" @click="downloadExport">
          继续下载
        </button>
      </div>
    </dialog>
    <dialog
      ref="restoreDialog"
      class="confirm-dialog"
      aria-labelledby="restore-title"
      :aria-busy="busy === 'restoring'"
      @cancel.prevent="cancelRestore"
    >
      <h2 id="restore-title">
        {{ busy === "restoring" ? "正在恢复数据库" : "确认恢复数据库" }}
      </h2>
      <p class="restore-path" dir="auto">{{ restoreSelection?.path }}</p>
      <progress v-if="busy==='restoring'" aria-label="正在恢复数据库"/>
      <p v-if="busy === 'restoring'" role="status">
        正在等待当前任务结束，随后备份现有数据库、恢复并重新连接。请保持客户端开启。
      </p>
      <template v-else>
        <p>
          客户端会等待当前任务结束，保留恢复前的数据库副本，再用所选备份替换数据库。备份里的未完成任务需核对后手动重试。
        </p>
        <p>
          此操作不回滚媒体文件，也不恢复独立密钥。恢复后可能需要用备份中的密码重新登录。
        </p>
        <div class="dialog-actions">
          <button type="button" autofocus @click="cancelRestore">取消</button>
          <button type="button" class="danger" @click="confirmRestore">
            确认恢复
          </button>
        </div>
      </template>
    </dialog>
  </section>
</template>

<style scoped>
.restore-path {
  overflow-wrap: anywhere;
}
.platform-prefix {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}
.scanner-filter-title {
  border-block-start: 1px solid var(--hairline);
  padding-block-start: var(--space-5);
}
.compatibility-dependency {
  color: var(--warning);
}
.compatibility-heading,
.platform-list {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
}
.compatibility-heading {
  gap: var(--space-2) var(--space-3);
}
.platform-list {
  gap: var(--space-2);
}
.settings-system-list {
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
}
.settings-system-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-3) var(--space-5);
  padding: var(--space-4);
}
.settings-system-row + .settings-system-row {
  border-block-start: 1px solid var(--hairline);
}
.settings-system-copy,
.settings-system-detail {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
}
.settings-system-detail {
  grid-column: 1 / -1;
  overflow-wrap: anywhere;
  margin: 0;
}
.release-link {
  color: var(--foreground-link);
  text-decoration: underline;
  text-underline-offset: 0.2em;
}
.settings-system-detail pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  min-inline-size: 0;
  margin: 0;
}
@container settings-panel (max-width: 32rem) {
  .settings-system-row {
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
  }
}
</style>
