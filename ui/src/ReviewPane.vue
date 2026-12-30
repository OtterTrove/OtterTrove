<script setup lang="ts">
import {newIntentKey} from "./intent";

import AppSelect from "./components/AppSelect.vue";
import { useToast } from "./toast";
const toast = useToast();
import { useSessionEnabled } from "./session";
const sessionEnabled = useSessionEnabled();
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  submit,
  text,
  ApiError,
  label,
  type Detail,
  type Media,
  type MediaItem,
  type Page,
  type Metadata,
} from "./api";
import { locationState, navigate, lastMediaHash } from "./navigation";
import { displayPath, effective, fieldLabels, formatDate, mediaActivity, mediaStage, mediaTitle, organizeActions } from "./domain";
import MetadataEditor from "./MetadataEditor.vue";
import FileGrouping from "./FileGrouping.vue";
import { useMediaBatch } from "./mediaBatch";
import { usePreview } from "./planApproval";
import AppIcon from "./components/AppIcon.vue";
import StatusBadge from "./components/StatusBadge.vue";
const props = withDefaults(defineProps<{ id: string; section?: string }>(), {
  section: "review",
});
const emit = defineEmits<{
  dirty: [value: boolean];
}>();
const cache = useQueryClient();
type ReviewPanel = "queue" | "evidence";
const openPanel = ref<ReviewPanel>();
async function togglePanel(panel: ReviewPanel, event: MouseEvent) {
  openPanel.value = openPanel.value === panel ? undefined : panel;
  if (event.detail === 0 && openPanel.value) {
    await nextTick();
    document.getElementById("review-" + panel)?.focus({ preventScroll: true });
  }
}
watch(() => props.id, () => { openPanel.value = undefined; });
const identifierTypes: Record<string, string> = {
  normal: "标准番号",
  cid: "内容编号",
  fc2: "FC2",
  getchu: "Getchu",
  gyutto: "Gyutto",
  unknown: "待确认",
};
const sections = [
  { id: "review", title: "信息" },
  { id: "sources", title: "来源对照" },
  { id: "grouping", title: "文件分组" },
  { id: "translation", title: "译文" },
  { id: "history", title: "历史" },
  { id: "plans", title: "整理记录" },
];
const section = computed(() =>
  sections.some((item) => item.id === props.section) ? props.section : "review",
);
const query = useQuery({
    enabled: sessionEnabled,
    queryKey: computed(() => ["detail", props.id]),
    queryFn: () => request<Detail>(`/media/${encodeURIComponent(props.id)}`),
  }),
  detail = computed(() => query.data.value);
const draft = ref<Metadata>({}),
  locked = ref<Metadata>({}),
  changed = ref<string[]>([]),
  unlocked = ref<string[]>([]),
  identifier = ref(""),
  baselineIdentifier = ref(""),
  revision = ref(0),
  baseline = ref<Metadata>({});
const metadataDirty = ref(false),
  groupDirty = ref(false),
  invalid = ref(false),
  busy = ref(""),
  conflict = ref(false),
  focusField = ref("title"),
  differencesOnly = ref(true),
  overwriteTranslation = ref(false);
const grouping = ref<{
  save: (report?: (detail: string) => void) => Promise<boolean>;
  discard: () => void;
}>();
const dirty = computed(() => metadataDirty.value || groupDirty.value);
watch(dirty, (value) => emit("dirty", value));
onBeforeUnmount(() => emit("dirty", false));
const unfinishedPlan = computed(() => detail.value?.plans.find((plan) =>
  ["executing", "needs_attention"].includes(plan.status),
));
const readonly = computed(() => !!unfinishedPlan.value);
const current = computed(() =>
  detail.value ? effective(detail.value.media) : {},
);
const { selected } = useMediaBatch();
const batchReview = computed(() =>
  locationState.value.params.get("batch") === "1" && selected.value.has(props.id),
);
const batchItems = computed(() => Array.from(selected.value.values()));
const batchIndex = computed(() => batchItems.value.findIndex(item => item.id === props.id));
const queueLabel = computed(() => batchReview.value ? "所选条目" : "待办队列");
function reviewPath(id: string, section?: string) {
  const params = new URLSearchParams();
  if (batchReview.value) params.set("batch", "1");
  if (section) params.set("section", section);
  return `/media/${encodeURIComponent(id)}/review` + (params.size ? "?" + params : "");
}
function stepReview(delta: number) {
  const item = batchItems.value[batchIndex.value + delta];
  if (item) void navigate(reviewPath(item.id));
}
const queue = useQuery({
  queryKey: computed(() => ["review-queue", detail.value?.media.library_id]),
  queryFn: () =>
    request<Page<MediaItem>>(
      `/media?library_id=${encodeURIComponent(detail.value!.media.library_id)}&limit=50&phase=attention`,
    ),
  enabled: computed(() => sessionEnabled.value && !batchReview.value && !!detail.value),
});
const historyOffset = ref(0),
  history = useQuery({
    queryKey: computed(() => ["media-history", props.id, historyOffset.value]),
    queryFn: () =>
      request<{
        revisions: {
          revision: number;
          reason: string;
          metadata: Metadata;
          reviewed: Metadata;
          created_at: number;
        }[];
        sources: {
          id: string;
          source: string;
          status: string;
          created_at: number;
        }[];
      }>(`/media/${props.id}/history?offset=${historyOffset.value}&limit=50`),
    enabled: computed(
      () => sessionEnabled.value && section.value === "history",
    ),
  });
const historySelected = ref(0);
const versions = computed(() => history.data.value?.revisions || []);
const historyIndex = computed(() =>
  Math.min(historySelected.value, Math.max(0, versions.value.length - 1)),
);
const historyDiff = computed(() => {
  const value = versions.value[historyIndex.value],
    previous = versions.value[historyIndex.value + 1];
  if (!value) return [];
  const values = { ...value.metadata, ...value.reviewed },
    before = previous ? { ...previous.metadata, ...previous.reviewed } : {};
  return Object.keys(fieldLabels)
    .filter(
      (key) =>
        !previous ||
        JSON.stringify(values[key]) !== JSON.stringify(before[key]),
    )
    .map((key) => ({ key, before: before[key], value: values[key] }));
});
const sourceColumns = computed(
  () => detail.value?.sources.filter((source) => source.status === "ok") || [],
);
const comparisonFields = computed(() =>
  Object.keys(fieldLabels).filter((key) => {
    const values = sourceColumns.value.map((source) => source.data.data?.[key]);
    return (
      values.some((value) => value !== undefined) &&
      (!differencesOnly.value ||
        new Set([
          ...values.map((value) => JSON.stringify(value)),
          JSON.stringify(draft.value[key]),
        ]).size > 1)
    );
  }),
);
const translation = computed(
  () =>
    current.value.translation as
      | {
          id?: string;
          translation_id?: string;
          translated?: Metadata;
          original?: Metadata;
          engine?: string;
          language?: string;
        }
      | undefined,
);
const translationId = computed(
  () => translation.value?.id || translation.value?.translation_id || "",
);
const conflictFields = computed(() =>
  changed.value.filter(
    (key) =>
      JSON.stringify(baseline.value[key]) !==
      JSON.stringify(current.value[key]),
  ),
);
function reset(value = detail.value) {
  if (!value) return;
  draft.value = JSON.parse(JSON.stringify(effective(value.media)));
  baseline.value = JSON.parse(JSON.stringify(draft.value));
  locked.value = { ...(value.media.reviewed as Metadata) };
  identifier.value = value.media.identifier;
  baselineIdentifier.value = value.media.identifier;
  revision.value = value.media.revision;
  changed.value = [];
  unlocked.value = [];
  metadataDirty.value = false;
  conflict.value = false;
  invalid.value = false;
}
watch(
  () => props.id,
  () => {
    metadataDirty.value = false;
    groupDirty.value = false;
    historyOffset.value = 0;
    historySelected.value = 0;
    reset();
  },
);
watch(
  query.data,
  (value) => {
    if (value && value.media.id === props.id && batchReview.value) {
      selected.value.set(props.id, { ...selected.value.get(props.id)!, ...value.media });
    }
    if (value && !metadataDirty.value) reset(value);
  },
  { immediate: true },
);
function editField(key: string, value: unknown) {
  draft.value = { ...draft.value, [key]: value };
  locked.value = { ...locked.value, [key]: value };
  changed.value = [...new Set([...changed.value, key])];
  unlocked.value = unlocked.value.filter((field) => field !== key);
  metadataDirty.value = true;
}
function unlockField(key: string) {
  const value = { ...locked.value };
  delete value[key];
  locked.value = value;
  draft.value = {
    ...draft.value,
    [key]: (detail.value?.media.metadata as Metadata)?.[key],
  };
  unlocked.value = [...new Set([...unlocked.value, key])];
  changed.value = [...new Set([...changed.value, key])];
  metadataDirty.value = true;
}
function discard() {
  grouping.value?.discard();
  groupDirty.value = false;
  reset();
}
async function save(report?: (detail: string) => void): Promise<boolean> {
  if (groupDirty.value) return (await grouping.value?.save(report)) || false;
  if (!metadataDirty.value) return true;
  if (busy.value || invalid.value || readonly.value) return false;
  busy.value = "save";
  try {
    const fields = Object.fromEntries(
      changed.value
        .filter((key) => !unlocked.value.includes(key))
        .map((key) => [key, draft.value[key]]),
    );
    const result = await request<Media>(`/media/${props.id}/review`, {
      method: "PUT",
      body: JSON.stringify({
        revision: revision.value,
        fields,
        unlock: unlocked.value,
        ...(identifier.value !== baselineIdentifier.value
          ? { identifier: identifier.value }
          : {}),
      }),
    });
    metadataDirty.value = false;
    cache.setQueryData(["detail", props.id], {
      ...detail.value,
      media: result,
    });
    reset();
    await cache.invalidateQueries();
    toast.success("资料修改已保存，下次刮削会保留这些修改。");
    return true;
  } catch (cause) {
    if (cause instanceof ApiError && cause.status === 409) {
      conflict.value = true;
      await query.refetch();
      report?.("审阅版本已变化，请继续编辑并核对冲突。");
    } else
      (report || toast.error)(
        "保存修改失败：" +
          (cause instanceof Error ? cause.message : String(cause)),
      );
    return false;
  } finally {
    busy.value = "";
  }
}
function rebase() {
  if (identifier.value === baselineIdentifier.value)
    identifier.value = detail.value!.media.identifier;
  baselineIdentifier.value = detail.value!.media.identifier;
  const local = Object.fromEntries(
    changed.value.map((key) => [key, draft.value[key]]),
  );
  const fresh = JSON.parse(JSON.stringify(current.value));
  draft.value = { ...fresh, ...local };
  for (const key of unlocked.value)
    draft.value[key] = detail.value!.media.metadata[key];
  locked.value = { ...detail.value!.media.reviewed, ...local };
  for (const key of unlocked.value) delete locked.value[key];
  revision.value = detail.value!.media.revision;
  baseline.value = JSON.parse(JSON.stringify(current.value));
  conflict.value = false;
}
function changeSection(value: string) {
  void navigate(reviewPath(props.id, value));
}
async function tabKey(event: KeyboardEvent, index: number) {
  const keys = ["ArrowLeft", "ArrowRight", "Home", "End"];
  if (!keys.includes(event.key)) return;
  event.preventDefault();
  const next =
    event.key === "Home"
      ? 0
      : event.key === "End"
        ? sections.length - 1
        : (index + (event.key === "ArrowRight" ? 1 : -1) + sections.length) %
          sections.length;
  await navigate(
    reviewPath(props.id, sections[next].id),
    true,
  );
  await nextTick();
  document.getElementById("review-tab-" + sections[next].id)?.focus();
}
const scrapeKeys = new Map<string, string>();
async function scrape() {
  if (dirty.value) return;
  const origin = location.hash;
  const id=props.id;
  busy.value = "scrape";
  try {
    const key = scrapeKeys.get(props.id) || newIntentKey();
    scrapeKeys.set(props.id, key);
    const job = await submit({ kind: "scrape", media_ids: [props.id] }, key);
    scrapeKeys.delete(id);
    toast.info("刮削任务已加入队列。");
    await cache.invalidateQueries();
    if(location.hash===origin) await navigate(`/jobs/${job.job_id}`);
  } catch (cause) {
    toast.failed("提交刮削任务", cause);
  } finally {
    busy.value = "";
  }
}
const openPreview = usePreview();
async function translated(field: string, action: string) {
  if (!translationId.value || dirty.value) return;
  busy.value = "translation";
  try {
    const result = await request<{ media: Media; warnings: string[] }>(
      `/media/${props.id}/translation`,
      {
        method: "PUT",
        body: JSON.stringify({
          revision: revision.value,
          translation_id: translationId.value,
          fields: [field],
          action,
          overwrite_manual: overwriteTranslation.value,
        }),
      },
    );
    cache.setQueryData(["detail", props.id], {
      ...detail.value,
      media: result.media,
    });
    await cache.invalidateQueries();
    (result.warnings.length ? toast.warning : toast.success)(
      result.warnings.length
        ? result.warnings.join("；")
        : action === "adopt"
          ? "所选字段译文已采用。"
          : "所选字段译文已撤回。",
    );
  } catch (cause) {
    toast.failed("更新翻译", cause);
  } finally {
    busy.value = "";
  }
}
async function grouped(items: Media[]) {
  groupDirty.value = false;
  await cache.invalidateQueries();
  toast.success(`文件分组已保存，当前分配为 ${items.length} 个媒体条目。`);
}
defineExpose({ save, discard });
</script>
<template>
  <section
    class="review-workspace"
    @keydown.ctrl.s.prevent="!$event.isComposing && save()"
  >
    <div class="page-heading">
      <div>
        <button
          class="breadcrumb-back text-action"
          @click="navigate(lastMediaHash)"
        >
          <AppIcon name="back" />返回文件整理
        </button>
        <nav v-if="batchReview" class="batch-review-nav" aria-label="审阅所选">
          <button :disabled="batchIndex <= 0" @click="stepReview(-1)">上一项</button>
          <span role="status">{{ batchIndex + 1 }} / {{ batchItems.length }}</span>
          <button :disabled="batchIndex >= batchItems.length - 1" @click="stepReview(1)">下一项</button>
        </nav>
        <h1>{{ detail?.media.identifier || "影片审阅" }}</h1>
        <p>
          {{
            detail ? mediaTitle(detail.media) : "读取条目、关联文件与来源证据…"
          }}
        </p>
      </div>
      <button
        :disabled="!!busy || dirty || readonly || !detail?.media.identifier"
        @click="scrape"
      >
        <AppIcon name="refresh" />{{
          busy === "scrape" ? "正在提交刮削…" : text(current.title).trim() ? "重新刮削" : "刮削资料"
        }}
      </button>
    </div>
    <p v-if="query.error.value" class="feedback error" role="alert">
      {{ query.error.value.message }}
      <button @click="query.refetch()">重试读取</button>
    </p>
    <div v-if="query.isPending.value" class="skeleton-list">
      <div v-for="n in 5" :key="n" />
    </div>
    <template v-if="detail"
      ><div v-if="unfinishedPlan && section !== 'plans'" class="feedback warning">
        <AppIcon name="warning" /><span
          >这部影片还有整理任务。结束任务后可修改资料和分组。</span
        ><button @click="navigate(`/plans/${unfinishedPlan.id}`)">{{ unfinishedPlan.status === "executing" ? "查看整理进度" : "处理未完成的整理" }}</button>
      </div>
      <div
        v-if="(metadataDirty && detail.media.revision !== revision) || conflict"
        class="conflict-panel"
      >
        <h2>服务端内容已变化，本地修改仍保留</h2>
        <p>
          保存基于版本 {{ revision }}，服务端当前为
          {{ detail.media.revision }}。请先对照变化。
        </p>
        <div v-for="key in conflictFields" :key="key" class="conflict-row">
          <strong>{{ fieldLabels[key] }}</strong>
          <p>当前服务端：{{ text(current[key]) || "（空）" }}</p>
          <p>你的草稿：{{ text(draft[key]) || "（显式清空）" }}</p>
        </div>
        <div class="heading-actions">
          <button @click="discard">放弃本地修改，使用服务端版本</button
          ><button @click="rebase">保留本地修改，以新版本重新核对</button>
        </div>
      </div>
      <div class="review-tools">
        <button aria-controls="review-queue" :aria-expanded="openPanel === 'queue'"
          @click="togglePanel('queue', $event)">
          <AppIcon name="list" />{{ queueLabel }}<AppIcon name="chevron-down" />
        </button>
        <button class="evidence-toggle" aria-controls="review-evidence" :aria-expanded="openPanel === 'evidence'"
          @click="togglePanel('evidence', $event)">
          <AppIcon name="sources" />字段证据<AppIcon name="chevron-down" />
        </button>
      </div>
      <div class="review-layout">
        <aside class="review-queue" id="review-queue" tabindex="-1" :class="{ expanded: openPanel === 'queue' }">
          <div class="section-heading">
            <h2>{{ queueLabel }}</h2>
            <span class="muted small">{{ batchReview ? batchItems.length : queue.data.value?.total ?? "…" }}</span>
          </div>
          <p v-if="!batchReview && queue.error.value" class="small text-danger">
            {{ queue.error.value.message }}
          </p>
          <button
            v-for="item in batchReview ? batchItems : queue.data.value?.items"
            :key="item.id"
            :class="{ active: item.id === id }"
            :aria-current="item.id === id ? 'page' : undefined"
            @click="navigate(reviewPath(item.id))"
          >
            <strong class="mono">{{ item.identifier || "待确认标识" }}</strong
            ><small>{{ label(mediaStage(item)) }}<template v-if="mediaActivity(item)"> · {{ mediaActivity(item) }}</template></small>
          </button>
          <p v-if="!batchReview" class="muted small">当前工作目录，最多显示50项。</p>
        </aside>
        <div class="review-main">
          <div class="pane-tabs" role="tablist" aria-label="审阅内容">
            <button
              v-for="(item, index) in sections"
              :id="`review-tab-${item.id}`"
              :key="item.id"
              role="tab"
              :tabindex="section === item.id ? 0 : -1"
              :aria-selected="section === item.id"
              aria-controls="review-panel"
              :class="{ active: section === item.id }"
              @click="changeSection(item.id)"
              @keydown="tabKey($event, index)"
            >
              {{ item.title
              }}<span
                v-if="item.id === 'plans' && detail.plans.length"
                class="small"
              >
                {{ detail.plans.length }}</span
              >
            </button>
          </div>
          <div
            id="review-panel"
            role="tabpanel"
            :aria-labelledby="`review-tab-${section}`"
          >
            <form v-show="section === 'review'" @submit.prevent="save()">
              <div class="identity-card">
                <div class="field-heading">
                  <label for="media-identifier">规范标识</label
                  ><span class="field-origin">{{
                    detail.media.identification.manual_locked
                      ? "人工锁定"
                      : "自动识别"
                  }}</span>
                </div>
                <input
                  id="media-identifier"
                  v-model="identifier"
                  :disabled="readonly || !!busy || groupDirty"
                  required
                  @input="metadataDirty = true"
                />
                <p class="muted small">
                  类型
                  {{
                    identifierTypes[text(detail.media.identification.kind)] ||
                    text(detail.media.identification.kind)
                  }}
                  · 原始输入
                  {{ text(detail.media.identification.raw) || "未提供" }}
                </p>
              </div>
              <MetadataEditor
                :values="draft"
                :locked="locked"
                :disabled="readonly || !!busy || groupDirty"
                :changed="changed"
                @edit="editField"
                @unlock="unlockField"
                @focus="focusField = $event"
                @invalid="invalid = $event"
              />
            </form>
            <section v-if="section === 'sources'" class="source-matrix">
              <div class="section-heading">
                <p class="muted">采用的字段将在保存后生效。</p>
                <label class="checkbox-label"
                  ><input
                    v-model="differencesOnly"
                    type="checkbox"
                  />仅看差异</label
                >
              </div>
              <div v-if="!detail.sources.length" class="empty-state">
                <h2>尚无来源结果</h2>
                <p>刮削完成后可在这里比较各来源的资料。</p>
              </div>
              <div v-else>
                <div class="source-result-strip">
                  <div v-for="source in detail.sources" :key="source.source">
                    <strong class="mono">{{ source.source }}</strong
                    ><StatusBadge :status="source.status" />
                    <p v-if="source.error" class="small text-danger">
                      {{ source.error }}
                    </p>
                  </div>
                </div>
                <div v-if="sourceColumns.length" class="table-wrap">
                  <table class="comparison-table">
                    <thead>
                      <tr>
                        <th>字段</th>
                        <th class="adopted-column">当前采用值</th>
                        <th
                          v-for="source in sourceColumns"
                          :key="source.source"
                        >
                          {{ source.source }}
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      <tr v-for="key in comparisonFields" :key="key">
                        <th>{{ fieldLabels[key] }}</th>
                        <td class="adopted-column">
                          {{ text(draft[key]) || "（空）"
                          }}<small>{{
                            key in locked ? "人工锁定" : "来源合并"
                          }}</small>
                        </td>
                        <td
                          v-for="source in sourceColumns"
                          :key="source.source"
                        >
                          <p class="compare-value">
                            {{ text(source.data.data?.[key]) || "（空）" }}
                          </p>
                          <button
                            v-if="
                              source.data.data &&
                              Object.hasOwn(source.data.data, key)
                            "
                            class="text-action"
                            :disabled="readonly || !!busy || groupDirty"
                            @click="editField(key, source.data.data[key])"
                          >
                            采用此值
                          </button>
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
                <p
                  v-if="!comparisonFields.length && sourceColumns.length"
                  class="empty-note"
                >
                  当前没有符合条件的差异，可关闭“仅看差异”查看全部字段。
                </p>
              </div>
            </section>
            <section v-else-if="section === 'grouping'">
              <p v-if="metadataDirty" class="feedback warning">
                请先保存或放弃字段修改，再修复文件分组。
              </p>
            </section>
            <section v-else-if="section === 'translation'">
              <div v-if="!translation?.translated" class="empty-state">
                <h2>尚无译文</h2>
                <p>在翻译设置中启用引擎，重新刮削后可在这里审阅。</p>
                <button @click="navigate('/settings/translation')">
                  打开翻译设置
                </button>
              </div>
              <template v-else
                ><p class="context-note">
                  逐字段采用或撤回译文。原文保留；已有人工字段默认不会被覆盖。
                </p>
                <label class="checkbox-label"
                  ><input
                    v-model="overwriteTranslation"
                    type="checkbox"
                  />本次采用允许覆盖所选字段的人工值</label
                >
                <article
                  v-for="key in ['title', 'plot'].filter(
                    (key) => translation?.translated?.[key] !== undefined,
                  )"
                  :key="key"
                  class="translation-comparison"
                >
                  <h2>{{ fieldLabels[key] }}</h2>
                  <div class="translation-columns">
                    <div>
                      <h3>原文</h3>
                      <p>
                        {{
                          text(
                            translation.original?.[key] ??
                              detail.media.metadata[key],
                          ) || "未提供"
                        }}
                      </p>
                    </div>
                    <div>
                      <h3>译文</h3>
                      <p>{{ text(translation.translated[key]) }}</p>
                    </div>
                  </div>
                  <div class="heading-actions">
                    <button
                      :disabled="!translationId || dirty || readonly || !!busy"
                      @click="translated(key, 'adopt')"
                    >
                      仅采用{{ fieldLabels[key] }}</button
                    ><button
                      :disabled="
                        !translationId ||
                        dirty ||
                        readonly ||
                        !!busy ||
                        !(detail.media.review_provenance as Metadata)?.[key]
                      "
                      @click="translated(key, 'revert')"
                    >
                      撤回此次采用
                    </button>
                  </div>
                </article>
                <p v-if="!translationId" class="feedback warning">
                  这份旧译文没有可追踪的记录编号，请重新获取译文后采用。
                </p></template
              >
            </section>
            <section v-else-if="section === 'history'">
              <p v-if="history.error.value" class="feedback error">
                {{ history.error.value.message }}
              </p>
              <div v-if="versions.length">
                <label class="inline-label"
                  >查看版本<AppSelect
                    v-model="historySelected"
                    label="查看版本"
                    :options="
                      versions.map((item, value) => ({
                        value,
                        label:
                          '版本 ' +
                          item.revision +
                          ' · ' +
                          item.reason +
                          ' · ' +
                          formatDate(item.created_at),
                      }))
                    "
                /></label>
                <p class="context-note">
                  只读历史；{{
                    versions[historyIndex + 1]
                      ? "与上一版本比较变化字段。"
                      : "本页没有更早版本，显示该版本字段。"
                  }}
                  历史版本不能用于撤销文件操作。
                </p>
                <div class="table-wrap">
                  <table>
                    <thead>
                      <tr>
                        <th>字段</th>
                        <th>此前</th>
                        <th>该版本</th>
                      </tr>
                    </thead>
                    <tbody>
                      <tr v-for="row in historyDiff" :key="row.key">
                        <th>{{ fieldLabels[row.key] }}</th>
                        <td class="compare-value">
                          {{ text(row.before) || "（空）" }}
                        </td>
                        <td class="compare-value">
                          {{ text(row.value) || "（空）" }}
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </div>
              <p v-else class="empty-note">此范围暂无历史版本。</p>
              <div class="pagination">
                <span>每页最多50个版本及来源记录</span>
                <div>
                  <button
                    :disabled="historyOffset === 0"
                    @click="
                      historyOffset = Math.max(0, historyOffset - 50);
                      historySelected = 0;
                    "
                  >
                    较新</button
                  ><button
                    :disabled="versions.length < 50"
                    @click="
                      historyOffset += 50;
                      historySelected = 0;
                    "
                  >
                    较早
                  </button>
                </div>
              </div>
            </section>
            <section v-else-if="section === 'plans'">
              <div v-if="!detail.plans.length" class="empty-state">
                <h2>尚无整理记录</h2>
              </div>
              <article
                v-for="plan in detail.plans"
                :key="plan.id"
                class="plan-history-row"
              >
                <span>{{ organizeActions[plan.mode ?? ""] || "整理文件" }} · {{ formatDate(plan.created_at) }}</span>
                <StatusBadge :status="plan.status" :caption="plan.status === 'needs_attention' ? '整理未完成' : undefined" /><button
                  class="text-action"
                  @click="navigate(`/plans/${plan.id}`)"
                >
                  {{ plan.status === "needs_attention" ? "处理未完成的整理" : "查看整理详情" }} <AppIcon name="arrow" />
                </button>
              </article>
            </section>
            <div v-show="section === 'grouping'">
              <FileGrouping
                ref="grouping"
                :detail="detail"
                :disabled="readonly || !!busy || metadataDirty"
                @saved="grouped"
                @dirty="groupDirty = $event"
              />
            </div>
          </div>
          <div v-if="section !== 'grouping' && (section !== 'plans' || dirty)" class="save-bar">
            <span :class="['small', dirty ? 'text-warning' : 'muted']">{{
              metadataDirty
                ? `${changed.length} 个字段修改尚未保存`
                : groupDirty
                  ? "文件分组有未保存修改"
                  : `${detail.files.length} 个关联文件`
            }}</span>
            <div class="heading-actions">
              <button v-if="groupDirty" @click="changeSection('grouping')">
                返回分组修改
              </button>
              <button v-if="metadataDirty" :disabled="!!busy" @click="discard">
                放弃修改</button
              ><button
                v-if="metadataDirty"
                :disabled="!!busy || readonly || invalid"
                @click="save()"
              >
                {{ busy === "save" ? "保存中…" : "保存修改" }}</button
              ><button
                class="primary"
                :disabled="
                  !!busy ||
                  dirty ||
                  readonly ||
                  !text(draft.title).trim() ||
                  detail.media.grouping_state !== 'ready'
                "
                @click="openPreview([detail.media])"
              >
                整理文件…
                <AppIcon name="arrow" />
              </button>
            </div>
          </div>
        </div>
        <aside class="field-evidence" id="review-evidence" tabindex="-1" :class="{ expanded: openPanel === 'evidence' }">
          <div class="section-heading">
            <h2>字段证据</h2>
            <AppIcon name="sources" />
          </div>
          <label
            >当前字段<AppSelect
              v-model="focusField"
              label="当前字段"
              :options="
                Object.entries(fieldLabels).map(([value, label]) => ({
                  value,
                  label,
                }))
              "
          /></label>
          <div class="evidence-current">
            <small>{{ focusField in locked ? "人工锁定" : "来源值" }}</small>
            <p>{{ text(draft[focusField]) || "（空）" }}</p>
          </div>
          <article
            v-for="source in sourceColumns.filter(
              (source) => source.data.data?.[focusField] !== undefined,
            )"
            :key="source.source"
            class="evidence-candidate"
          >
            <strong class="mono">{{ source.source }}</strong>
            <p>{{ text(source.data.data?.[focusField]) || "（空）" }}</p>
            <button
              class="text-action"
              :disabled="readonly || !!busy || groupDirty"
              @click="editField(focusField, source.data.data?.[focusField])"
            >
              采用此值
            </button>
          </article>
          <details>
            <summary>关联文件 · {{ detail.files.length }}</summary>
            <p v-for="file in detail.files" :key="file.id" class="path small">
              {{ displayPath(file.path) }}
            </p>
          </details>
        </aside>
      </div></template
    >
  </section>
</template>

<style scoped>
.batch-review-nav {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-3);
  margin-block: var(--space-3);
}
</style>
