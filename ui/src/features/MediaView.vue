<script setup lang="ts">
import { newIntentKey } from "../intent";

import SearchField from "../components/SearchField.vue";
import AppSelect from "../components/AppSelect.vue";
import { useToast } from "../toast";
const toast = useToast();
import { useSessionEnabled } from "../session";
const sessionEnabled = useSessionEnabled();
import { measuredRange, progressKey } from "../progress";
import { computed, inject, nextTick, onUnmounted, ref, watch } from "vue";
import { useQueries, useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  submit,
  type Job,
  type MediaItem,
  type Metadata,
  type QueueRemoval,
  type QueueRemovalResult,
  type WorkDirectory,
  type Page,
} from "../api";
import { locationState, navigate } from "../navigation";
import { displayPath, mediaActivity, mediaFollowup, mediaNote, mediaStage, mediaStages, mediaTitle } from "../domain";
import AppIcon from "../components/AppIcon.vue";
import JobProgress from "../components/JobProgress.vue";
import StatusBadge from "../components/StatusBadge.vue";
import { useMediaBatch } from "../mediaBatch";
import { usePreview } from "../planApproval";
const cache = useQueryClient();
const live=inject(progressKey);
function fileProgress(item:MediaItem) {
  if(!item.activity_job_id || !["organizing","resetting"].includes(item.activity??"")) return;
  return measuredRange(live?.value[item.activity_job_id]);
}
const params = computed(() => locationState.value.params);
const library = computed(() => params.value.get("library") || ""),
  phase = computed(() => params.value.get("phase") || ""),
  stage = computed(() => params.value.get("stage") || ""),
  search = computed(() => params.value.get("q") || ""),
  page = computed(() =>
    Math.max(0, Number.parseInt(params.value.get("page") || "0") || 0),
  ),
  limit = computed(() =>
    [50, 100, 200].includes(Number(params.value.get("limit")))
      ? Number(params.value.get("limit"))
      : 50,
  ),
  view = computed(() =>
    params.value.get("view") === "cards" ? "cards" : "list",
  );
const searchInput = ref(search.value),
  busy = ref("");
const {selected,open:openBatch,running:batchRunning}=useMediaBatch();
const showMore = ref(false);
watch(()=>selected.value.size, size=>{ if(!size) showMore.value=false; });
function reviewSelected(){
  const first=selected.value.keys().next().value;
  if(first) void navigate(`/media/${encodeURIComponent(first)}/review?batch=1`);
}
const submissionKeys = new Map<string, string>();
function intentKey(signature: string) {
  const key = submissionKeys.get(signature) || newIntentKey();
  submissionKeys.set(signature, key);
  return key;
}
const openPreview = usePreview();
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;
const libraries = useQuery({
  enabled: sessionEnabled,
  queryKey: ["work-directories"],
  queryFn: () => request<WorkDirectory[]>("/work-directories"),
});
const media = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => [
    "media",
    library.value,
    phase.value,
    stage.value,
    search.value,
    page.value,
    limit.value,
  ]),
  queryFn: ({ signal }) =>
    request<Page<MediaItem>>(
      `/media?library_id=${encodeURIComponent(library.value)}&phase=${encodeURIComponent(phase.value)}&stage=${encodeURIComponent(stage.value)}&q=${encodeURIComponent(search.value)}&offset=${page.value * limit.value}&limit=${limit.value}`,
      { signal },
    ),
});
const scanDialog = ref<HTMLDialogElement>();
const removalDialog = ref<HTMLDialogElement>();
const queueHeading = ref<HTMLHeadingElement>();
const removal = ref<QueueRemoval>();
const removalTitle = ref("");
const removalError = ref("");
const filtered = computed(() => !!(library.value || phase.value || stage.value || search.value));
const canClear = computed(() =>
  !busy.value && !batchRunning.value && !media.error.value &&
  !!media.data.value?.total,
);
function removalName(item: MediaItem) {
  return item.identifier || item.identification?.raw || mediaTitle(item);
}
function protectedItem(item: MediaItem) {
  return item.phase === "needs_attention" ||
    (item.activity === "scrape_queued" && !!item.activity_job_id && live?.value[item.activity_job_id]?.kind === "scrape") ||
    ["scraping", "organizing", "reset_queued", "resetting"].includes(item.activity ?? "");
}
function openRemoval(items?: MediaItem[]) {
  if (busy.value || batchRunning.value || items?.length === 0) return;
  removal.value = items
    ? { scope: "selected", media_ids: items.map(item => item.id) }
    : { scope: "all" };
  removalTitle.value = !items
    ? "清空整理队列？"
    : items.length === 1
      ? `将「${removalName(items[0])}」移出队列？`
      : `将所选 ${items.length} 项移出队列？`;
  removalError.value = "";
  removalDialog.value?.showModal();
}
async function confirmRemoval() {
  const target = removal.value;
  if (!target || busy.value || batchRunning.value) return;
  busy.value = "remove";
  removalError.value = "";
  const selection = selected.value;
  try {
    const { removed, retained } = await request<QueueRemovalResult>("/media/queue/remove", {
      method: "POST", body: JSON.stringify(target),
    });
    if (removed || !retained) {
      if (target.scope === "all") selection.clear();
      else for (const id of target.media_ids) selection.delete(id);
    }
    removalDialog.value?.close();
    if (retained) {
      toast.warning(`${removed ? `已移出 ${removed} 项，` : ""}保留了 ${retained} 项正在处理或待核对的条目。`);
    } else if (removed) {
      toast.success(target.scope === "all"
        ? `已清空整理队列，共移出 ${removed} 项。`
        : `已从整理队列移出 ${removed} 项。`);
    } else {
      toast.info("这些条目已不在整理队列中。");
    }
    await cache.invalidateQueries();
    await nextTick();
    if (document.activeElement === document.body) queueHeading.value?.focus({ preventScroll: true });
  } catch (cause) {
    removalError.value = cause instanceof Error ? cause.message : String(cause);
    if (!removalDialog.value?.open) toast.failed("移出队列", cause);
    void media.refetch();
  } finally {
    busy.value = "";
  }
}
const scanSelection = ref<string[]>([]);
const scanDone=ref(0);
const scanRows = ref<{ directoryId: string; name: string; jobId?: string; error?: string }[]>([]);
const scanQueries = useQueries({ queries: computed(() => scanRows.value.map(row => ({
  queryKey: row.jobId ? ["job", row.jobId] : ["scan-submission", row.directoryId],
  queryFn: ({ signal }: { signal: AbortSignal }) => request<{ job: Job }>(`/jobs/${row.jobId}`, { signal }),
  enabled: sessionEnabled.value && !!row.jobId,
  refetchInterval: (query: { state: { data?: { job: Job } } }) =>
    isScanActive(query.state.data?.job) ? 3000 : false,
}))) });
const scanResults = computed(() => scanRows.value.map((row, index) => {
  const lookup = scanQueries.value[index];
  const job = lookup?.data?.job;
  return { ...row, lookup, job, result: job?.result as Metadata | undefined };
}));
function isScanActive(job?: Job) {
  return !job || job.status === "queued" || job.status === "running";
}
const allDirectories = computed(() => (libraries.data.value ?? [])
  .filter(directory => !scanResults.value.some(row => row.directoryId === directory.id && row.jobId && isScanActive(row.job)))
  .map(row => row.id));
watch(() => scanResults.value.filter(row => row.job && !isScanActive(row.job)).map(row => `${row.jobId}:${row.job?.status}`).join(), (done, previous) => {
  if (done && done !== previous) void cache.invalidateQueries({ queryKey: ["media"] });
});
function openScan() {
  if(busy.value) return;
  scanSelection.value = allDirectories.value.includes(library.value) ? [library.value] : allDirectories.value.length === 1 ? [...allDirectories.value] : [];
  scanDialog.value?.showModal();
}
const currentLibrary = computed(() =>
  libraries.data.value?.find((item) => item.id === library.value),
);
const allSelected = computed(
  () =>
    !!media.data.value?.items.length &&
    media.data.value.items.every((item) => selected.value.has(item.id)),
);
const mixed = computed(
  () =>
    !allSelected.value &&
    !!media.data.value?.items.some((item) => selected.value.has(item.id)),
);
function openFollowup(item: MediaItem) {
  const followup = mediaFollowup(item);
  if (followup) void navigate(followup.path);
}
function canOrganize(item: MediaItem) {
  return item.phase === "review" && !item.activity && mediaStage(item) !== "in_library";
}
function rowStage(item: MediaItem) {
  return item.activity === "scraping" || item.activity === "scrape_queued" ? item.activity : mediaStage(item);
}
function update(
  values: Record<string, string | number>,
  clear = true,
  replace = false,
) {
  const next = new URLSearchParams(params.value);
  for (const [key, value] of Object.entries(values)) {
    if (value === "") next.delete(key);
    else next.set(key, String(value));
  }
  if (!("page" in values)) next.delete("page");
  if (clear) selected.value = new Map();
  void navigate("/media?" + next.toString(), replace);
}
watch(search, (value) => {
  searchInput.value = value;
});
watch(media.data, (data) => {
  if (data && page.value > 0 && page.value * limit.value >= data.total) {
    update({ page: Math.max(0, Math.ceil(data.total / limit.value) - 1) }, false, true);
  }
  for (const item of data?.items ?? []) {
    if (selected.value.has(item.id)) selected.value.set(item.id, item);
  }
}, { immediate: true });
watch(searchInput, (value) => {
  clearTimeout(timer);
  timer = setTimeout(() => {
    if (value !== search.value) update({ q: value }, true, true);
  }, 300);
});
onUnmounted(() => {
  disposed = true;
  clearTimeout(timer);
});
function toggle(item: MediaItem) {
  if (selected.value.has(item.id)) selected.value.delete(item.id);
  else selected.value.set(item.id, item);
}
function toggleAll() {
  const clear = allSelected.value;
  for (const item of media.data.value?.items || []) {
    if (clear) selected.value.delete(item.id);
    else selected.value.set(item.id, item);
  }
}
async function scan() {
  if (!scanSelection.value.length) return;
  busy.value = "scan";
  scanDone.value=0;
  const directories = (libraries.data.value ?? []).filter(row => scanSelection.value.includes(row.id));
  await Promise.all(directories.map(async row => {
    try {
      await submitScan(row.id, row.name);
    } finally { scanDone.value++; }
  }));
  if (disposed && sessionEnabled.value) {
    const submitted = scanRows.value.filter(row => directories.some(dir => dir.id === row.directoryId) && !row.error).length;
    if (submitted) toast.info(`已提交 ${submitted} 个工作目录的扫描任务。`);
    for (const row of scanRows.value.filter(row => row.error && directories.some(dir => dir.id === row.directoryId))) {
      toast.error(`${row.name}：${row.error}`);
    }
  }
  scanDialog.value?.close();
  busy.value = "";
}
function setScanRow(row: (typeof scanRows.value)[number]) {
  const index = scanRows.value.findIndex(entry => entry.directoryId === row.directoryId);
  if (index === -1) scanRows.value.push(row);
  else scanRows.value[index] = row;
}
async function submitScan(directoryId: string, name: string, jobId?: string) {
  const intent = "scan:" + directoryId;
  try {
    if (jobId) {
      await request(`/jobs/${jobId}/retry`, { method: "POST" });
      await cache.invalidateQueries({ queryKey: ["job", jobId] });
    } else {
      const job = await submit({ kind: "scan", library_id: directoryId }, intentKey(intent));
      submissionKeys.delete(intent);
      jobId = job.job_id;
    }
    setScanRow({ directoryId, name, jobId });
    void cache.invalidateQueries({ queryKey: ["jobs"] });
  } catch (cause) {
    setScanRow({ directoryId, name, jobId, error: cause instanceof Error ? cause.message : String(cause) });
  }
}
async function retryScan(row: (typeof scanRows.value)[number]) {
  if (busy.value) return;
  busy.value = "scan-retry";
  try {
    await submitScan(row.directoryId, row.name, row.jobId);
  } finally {
    busy.value = "";
  }
}
async function scrape(items: MediaItem[]) {
  if (busy.value || !items.length || items.some((item) => !item.identifier)) return;
  const origin=locationState.value;
  busy.value = "scrape";
  try {
    const ids = items.map((item) => item.id).sort();
    const intent = "scrape:" + JSON.stringify(ids);
    const count = ids.length;
    const job = await submit(
      { kind: "scrape", media_ids: ids },
      intentKey(intent),
    );
    submissionKeys.delete(intent);
    for (const id of ids) selected.value.delete(id);
    toast.info(`已提交 ${count} 项刮削任务，完成后可审阅资料。`);
    await cache.invalidateQueries();
    if(locationState.value===origin) await navigate(`/jobs/${job.job_id}`);
  } catch (cause) {
    toast.failed("提交刮削任务", cause);
  } finally {
    busy.value = "";
  }
}
</script>
<template>
  <section>
    <div class="page-heading">
      <div>
        <h1 ref="queueHeading" tabindex="-1">文件整理</h1>
        <p>刮削获取资料，审阅后整理文件。</p>
        <p v-if="currentLibrary">
          <span>{{ currentLibrary.name }}</span> ·
          <span class="path" :title="displayPath(currentLibrary.path)">{{
            displayPath(currentLibrary.path)
          }}</span>
        </p>
      </div>
      <div class="heading-actions">
        <button class="quiet" :disabled="!canClear" @click="openRemoval()">清空队列…</button>
        <button @click="navigate('/settings/work-directories')">
          <AppIcon name="plus" />添加工作目录</button
        ><button
          class="primary"
          :disabled="!!busy || !allDirectories.length"
          @click="openScan"
        >
          <AppIcon name="refresh" />{{
            busy === "scan" ? "正在提交…" : "扫描目录"
          }}
        </button>
      </div>
    </div>
    <div
      v-if="media.error.value || libraries.error.value"
      class="feedback error"
      role="alert"
    >
      <span>{{
        media.error.value?.message || libraries.error.value?.message
      }}</span
      ><button v-if="media.error.value" @click="media.refetch()">
        重试读取
      </button>
    </div>
    <section v-if="scanResults.length" class="panel scan-results" aria-labelledby="scan-results-title">
      <h2 id="scan-results-title">目录扫描</h2>
      <ul>
        <li v-for="row in scanResults" :key="row.directoryId" class="scan-result">
          <div class="scan-result-heading">
            <strong>{{ row.name }}</strong>
            <StatusBadge v-if="row.job" :status="row.job.status" />
          </div>
          <JobProgress v-if="row.job" :job="row.job" compact />
          <p v-else-if="row.jobId && !row.lookup.isError" role="status">正在读取扫描状态…</p>
          <p v-if="row.result?.files != null" role="status">已索引 {{ row.result.files }} 个文件<template v-if="row.result.media != null">，识别 {{ row.result.media }} 项</template></p>
          <p v-if="row.result?.scan_errors" class="feedback">{{ row.result.scan_errors }} 个目录项无法读取</p>
          <p v-if="row.error || row.job?.error" class="feedback error" role="alert">{{ row.error || row.job?.error }}</p>
          <p v-else-if="row.lookup.isError" class="feedback error">无法读取扫描状态</p>
          <div class="scan-result-actions">
            <a v-if="row.jobId" :href="`#/jobs/${row.jobId}`" @click.prevent="navigate(`/jobs/${row.jobId}`)">查看任务</a>
            <button v-if="!row.jobId || ['failed', 'cancelled'].includes(row.job?.status ?? '')" :disabled="!!busy" @click="retryScan(row)">重试扫描</button>
            <button v-else-if="row.lookup.isError" @click="row.lookup.refetch()">刷新状态</button>
          </div>
        </li>
      </ul>
    </section>
    <div class="browse-tools">
      <div class="library-toolbar" :class="{ 'batch-active': selected.size }">
        <template v-if="selected.size">
          <strong role="status">已选 {{selected.size}} 项</strong>
          <button :disabled="!!busy || batchRunning" @click="openBatch('scrape')">批量刮削…</button>
          <button :disabled="batchRunning" @click="reviewSelected">审阅所选</button>
          <button class="primary" :disabled="!!busy || batchRunning || selected.size>50"
            @click="openPreview([...selected.values()], id => selected.delete(id))">
            {{ selected.size>1 ? "批量整理…" : "整理文件…" }}
          </button>
          <button :aria-expanded="showMore" aria-controls="batch-more" @click="showMore=!showMore">
            更多操作 <AppIcon name="chevron-down"/>
          </button>
          <button class="text-action" @click="selected = new Map()">清除选择</button>
          <div v-show="showMore" id="batch-more" role="group" aria-label="其他批量操作">
            <button :disabled="batchRunning" @click="openBatch('edit')">添加标签或分类…</button>
            <button :disabled="batchRunning" @click="openBatch('copy')">复制标识…</button>
            <button :disabled="batchRunning" @click="openBatch('cancel')">取消任务…</button>
            <button :disabled="batchRunning" @click="openBatch('reset')">重置整理…</button>
            <button :disabled="!!busy || batchRunning" @click="openRemoval([...selected.values()])">移出队列…</button>
          </div>
          <span class="muted small">翻页保留选择，切换筛选会清空选择。每次最多整理 50 项。</span>
        </template>
        <template v-else
          ><label class="inline-label"
            >工作目录<AppSelect
              :model-value="library"
              @update:model-value="update({ library: String($event) })"
              label="工作目录"
              :options="[
                { value: '', label: '全部工作目录' },
                ...(libraries.data.value || []).map((i) => ({
                  value: i.id,
                  label: i.name,
                })),
              ]"
          /></label>
          <SearchField v-model="searchInput" label="搜索标识或有效标题" placeholder="搜索标识或标题" :maxlength="100" />
          <div class="view-switch" role="group" aria-label="显示方式">
            <button
              class="icon-button"
              :class="{ active: view === 'list' }"
              aria-label="列表视图"
              :aria-pressed="view === 'list'"
              @click="update({ view: 'list' }, false)"
            >
              <AppIcon name="list" /></button
            ><button
              class="icon-button"
              :class="{ active: view === 'cards' }"
              aria-label="卡片视图"
              :aria-pressed="view === 'cards'"
              @click="update({ view: 'cards' }, false)"
            >
              <AppIcon name="grid" />
            </button></div
        ></template>
      </div>
      <div class="filter-tabs phase-filters" role="group" aria-label="媒体处理阶段">
        <button
          v-for="item in [{ id: '', label: '全部' }, ...mediaStages]"
          :key="item.id"
          :class="{ active: !phase && stage === item.id }"
          :aria-pressed="!phase && stage === item.id"
          @click="update({ stage: item.id, phase: '' })"
        >
          {{ item.label }}
        </button>
      </div>
      <div v-if="phase" class="muted small">
        当前按待办筛选
        <button class="text-action" @click="update({ phase: '', stage: '' })">清除待办筛选</button>
      </div>
    </div>
    <label v-if="view==='cards' && media.data.value?.items.length" class="checkbox-label card-selection">
      <input type="checkbox" :checked="allSelected" :indeterminate="mixed" @change="toggleAll"/>
      选择当前页全部条目
    </label>
    <div
      v-if="media.isPending.value"
      class="skeleton-list"
      aria-label="正在读取媒体"
    >
      <div v-for="n in 6" :key="n" />
    </div>
    <div
      v-else-if="!media.data.value?.total && !media.error.value"
      class="empty-state"
    >
      <AppIcon name="media" />
      <h2>{{ search || phase || stage ? "当前筛选没有条目" : "整理队列为空" }}</h2>
      <button v-if="search || phase || stage" @click="update({ q: '', phase: '', stage: '' })">
        清除筛选</button
      ><button v-else-if="allDirectories.length" :disabled="!!busy" @click="openScan">
        扫描工作目录</button
      ><button
        v-else-if="!libraries.data.value?.length"
        class="primary"
        @click="navigate('/settings/work-directories')"
      >
        添加工作目录
      </button>
    </div>
    <template v-else-if="media.data.value"
      ><div v-if="view === 'list'" class="table-wrap">
        <table>
          <thead>
            <tr>
              <th class="selection-cell">
                <input
                  type="checkbox"
                  :checked="allSelected"
                  :indeterminate="mixed"
                  aria-label="选择当前页全部条目"
                  @change="toggleAll"
                />
              </th>
              <th>标识 / 标题</th>
              <th>处理阶段</th>
              <th class="optional-column">待办原因</th>
              <th class="optional-column numeric">文件</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="item in media.data.value.items"
              :key="item.id"
              :class="{ selected: selected.has(item.id) }"
            >
              <td>
                <input
                  type="checkbox"
                  :checked="selected.has(item.id)"
                  :aria-label="`选择 ${item.identifier || '待确认条目'}`"
                  @change="toggle(item)"
                />
              </td>
              <td class="media-title">
                <strong class="mono">{{
                  item.identifier || "待确认标识"
                }}</strong
                ><span :title="mediaTitle(item)">{{ mediaTitle(item) }}</span>
              </td>
              <td>
                <StatusBadge :status="rowStage(item)" :caption="rowStage(item) !== mediaStage(item) ? mediaActivity(item) : undefined" />
                <div v-if="rowStage(item) === mediaStage(item) && mediaActivity(item)" class="file-activity small muted">{{ mediaActivity(item) }}</div>
                <progress v-if="fileProgress(item)" v-bind="fileProgress(item)" class="file-meter" :aria-label="item.identifier+' 的文件进度'"/>
              </td>
              <td class="optional-column">
                <span class="muted small">{{ mediaNote(item) }}</span>
              </td>
              <td class="optional-column numeric">{{ item.file_count }}</td>
              <td>
                <div class="media-actions">
                  <button class="text-action" @click="navigate(`/media/${item.id}/review`)">审阅</button>
                  <button v-if="mediaFollowup(item)" @click="openFollowup(item)">{{ mediaFollowup(item)?.label }}</button>
                  <button v-else-if="item.phase === 'unscraped' && !item.activity && mediaStage(item) !== 'in_library'" :disabled="!!busy" @click="scrape([item])">刮削</button>
                  <button v-else-if="canOrganize(item)" :disabled="!!busy" @click="openPreview([item], id => selected.delete(id))">整理…</button>
                  <button v-if="!protectedItem(item)" class="quiet remove-item" :disabled="!!busy || batchRunning"
                    :aria-label="`将 ${removalName(item)} 移出队列`" title="移出队列" @click="openRemoval([item])">移出</button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="media-grid">
        <article
          v-for="item in media.data.value.items"
          :key="item.id"
          :class="['media-card', { selected: selected.has(item.id) }]"
        >
          <div class="media-card-art">
            <AppIcon name="media" /><strong class="mono">{{
              item.identifier || "待确认标识"
            }}</strong
            ><input
              type="checkbox"
              :checked="selected.has(item.id)"
              :aria-label="`选择 ${item.identifier || '待确认条目'}`"
              @change="toggle(item)"
            />
          </div>
          <div class="media-card-content">
            <StatusBadge :status="rowStage(item)" :caption="rowStage(item) !== mediaStage(item) ? mediaActivity(item) : undefined" />
            <span v-if="rowStage(item) === mediaStage(item) && mediaActivity(item)" class="file-activity muted small">{{ mediaActivity(item) }}</span>
            <progress v-if="fileProgress(item)" v-bind="fileProgress(item)" class="file-meter" :aria-label="item.identifier+' 的文件进度'"/>
            <h2>{{ mediaTitle(item) }}</h2>
            <p class="muted small">{{ item.file_count }} 个关联文件<span v-if="mediaNote(item)"> · {{ mediaNote(item) }}</span></p>
            <div class="media-actions">
              <button class="text-action" @click="navigate(`/media/${item.id}/review`)">进入审阅</button>
              <button v-if="mediaFollowup(item)" @click="openFollowup(item)">{{ mediaFollowup(item)?.label }}</button>
              <button v-else-if="item.phase === 'unscraped' && !item.activity && mediaStage(item) !== 'in_library'" :disabled="!!busy" @click="scrape([item])">刮削</button>
              <button v-else-if="canOrganize(item)" :disabled="!!busy" @click="openPreview([item], id => selected.delete(id))">整理…</button>
              <button v-if="!protectedItem(item)" class="quiet remove-item" :disabled="!!busy || batchRunning"
                :aria-label="`将 ${removalName(item)} 移出队列`" title="移出队列" @click="openRemoval([item])">移出</button>
            </div>
          </div>
        </article>
      </div>
      <div class="pagination">
        <span
          >共 {{ media.data.value.total }} 项 · 第 {{ page + 1 }} /
          {{ Math.max(1, Math.ceil(media.data.value.total / limit)) }} 页</span
        >
        <div class="pagination-actions">
          <label class="inline-label"
            >每页<AppSelect
              :model-value="limit"
              @update:model-value="update({ limit: String($event) }, false)"
              label="每页"
              :options="
                [50, 100, 200].map((value) => ({ value, label: String(value) }))
              " /></label
          ><button
            v-if="page > 0 || media.data.value.total > limit"
            :disabled="page === 0"
            @click="update({ page: page - 1 }, false)"
          >
            上一页</button
          ><button
            v-if="page > 0 || media.data.value.total > limit"
            :disabled="(page + 1) * limit >= media.data.value.total"
            @click="update({ page: page + 1 }, false)"
          >
            下一页
          </button>
        </div>
      </div></template
    >
    <dialog ref="removalDialog" class="confirm-dialog queue-removal" aria-labelledby="removal-title"
      aria-describedby="removal-impact" @cancel="busy === 'remove' && $event.preventDefault()">
      <h2 id="removal-title">{{ removalTitle }}</h2>
      <div id="removal-impact">
        <p v-if="removal?.scope === 'all'">
          {{ filtered ? "范围包含所有工作目录和当前筛选之外的条目。" : `所有工作目录共 ${media.data.value?.total} 项。` }}
        </p>
        <p>将取消相关的排队任务，作废未执行的整理计划。正在处理或待核对的条目会保留。</p>
        <p>不会删除文件、媒体库记录或审阅资料。重新扫描到的视频会再次加入队列。</p>
      </div>
      <p v-if="removalError" class="feedback error" role="alert">{{ removalError }}</p>
      <div class="dialog-actions">
        <button autofocus :disabled="!!busy" @click="removalDialog?.close()">取消</button>
        <button class="danger" :disabled="!!busy || batchRunning" @click="confirmRemoval">
          {{ busy === "remove" ? "正在移出…" : removal?.scope === "all" ? "清空队列" : "移出队列" }}
        </button>
      </div>
    </dialog>
    <dialog ref="scanDialog" class="confirm-dialog" aria-labelledby="scan-title">
      <h2 id="scan-title">扫描工作目录</h2>
      <p>扫描会识别文件并建立待处理列表。整理文件须另行确认。</p>
      <label class="scan-option"><input type="checkbox" :checked="scanSelection.length === allDirectories.length" :indeterminate="scanSelection.length > 0 && scanSelection.length < allDirectories.length" :disabled="!!busy" @change="scanSelection = ($event.target as HTMLInputElement).checked ? [...allDirectories] : []" />全选</label>
      <div class="scan-options">
        <label v-for="row in libraries.data.value" :key="row.id" class="scan-option">
          <input v-model="scanSelection" type="checkbox" :value="row.id" :disabled="!!busy || !allDirectories.includes(row.id)" />
          <span>{{ row.name }}<small class="path muted">{{ displayPath(row.path) }}</small></span>
        </label>
      </div>
      <progress v-if="busy==='scan'" aria-label="提交扫描任务" :max="scanSelection.length" :value="scanDone"/>
      <div class="dialog-actions">
        <button type="button" @click="scanDialog?.close()">{{busy?"后台继续提交":"取消"}}</button>
        <button type="button" class="primary" :disabled="!!busy || !scanSelection.length" @click="scan">{{ busy ? "正在提交…" : `扫描 ${scanSelection.length} 个目录` }}</button>
      </div>
    </dialog>
  </section>
</template>

<style scoped>
#batch-more { display:flex; flex-wrap:wrap; gap:var(--space-3); flex-basis:100%; }
.card-selection { margin-bottom:var(--space-4); width:fit-content; }
.file-meter { display:block; height:.6rem; width:4.5rem; }
.file-activity { margin-block-start: var(--space-2); }
.scan-results { margin-block-end: var(--space-4); }
.scan-results ul { padding: 0; margin: 0; list-style: none; }
.scan-result { padding-block: var(--space-3); overflow-wrap: anywhere; }
.scan-result + .scan-result { border-top: 1px solid var(--hairline); }
.scan-result p { margin-block: var(--space-2); }
.scan-result-heading, .scan-result-actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-3); }
.media-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  white-space: nowrap;
}
.remove-item { color: var(--muted); padding-inline: var(--space-3); }
.remove-item:hover:not(:disabled) { color: var(--danger); background: var(--danger-soft); border-color: transparent; }
.media-card .media-actions { flex-wrap: wrap; }
.media-card .remove-item { margin-inline-start: auto; }
@media (min-width: 760px) {
  td .remove-item { margin-inline-start: auto; }
}
.queue-removal { overflow-wrap: anywhere; }
.queue-removal p { margin: var(--space-4) 0; }
.queue-removal .dialog-actions { margin-top: var(--space-6); }
@media (max-width: 759px) {
  .heading-actions button { padding-inline: var(--space-3); }
  td .media-actions { flex-direction: column; gap: 0; }
  td .media-actions:has(.remove-item) {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    width: calc(2 * var(--touch-h));
  }
  td .media-actions > :not(.text-action, .remove-item) { grid-area: 2 / 1 / 3 / -1; }
  td .media-actions button { white-space: normal; max-width: 6.5rem; }
  td .media-actions .remove-item { white-space: nowrap; padding-inline: var(--space-2); }
  td .status-badge { white-space: nowrap; align-items: center; }
  .batch-active { align-items: center; }
  #batch-more { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .media-title strong, .media-title > span {
    max-width: clamp(5rem, 23vw, 10rem);
    overflow: hidden;
    text-overflow: ellipsis;
  }
}
.scan-options {
  max-height: 42dvh;
  overflow: auto;
  margin-bottom: var(--space-5);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
}
.scan-option {
  flex-direction: row;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-3) var(--space-4);
  min-height: var(--touch-h);
  cursor: pointer;
  overflow-wrap: anywhere;
}
.scan-option + .scan-option { border-top: 1px solid var(--hairline); }
.scan-options .scan-option:has(:checked) { background: var(--selected); }
.scan-option:hover { background: var(--subtle); }
.scan-option small { display: block; overflow-wrap: anywhere; }
</style>
