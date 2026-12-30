<script setup lang="ts">
import { newIntentKey } from "../intent";

import { sourceNextStep } from "../sourceDiagnostic";
import SearchField from "../components/SearchField.vue";
import AppSelect from "../components/AppSelect.vue";
import { useToast } from "../toast";
const toast = useToast();
import { useSessionEnabled } from "../session";
const sessionEnabled = useSessionEnabled();
import SourceSettingsDialog from "./SourceSettingsDialog.vue";
import { groups, type Group, useSourceSettings } from "./useSourceSettings";
import { computed, onUnmounted, ref, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { request, submit, type Source } from "../api";
import { desktopScrollArea, locationState, navigate } from "../navigation";
import AppIcon from "../components/AppIcon.vue";
import StatusBadge from "../components/StatusBadge.vue";
const cache = useQueryClient();
const type = computed<Group>(() => {
    const id = locationState.value.params.get("type") || "normal";
    return Object.hasOwn(groups, id) ? (id as Group) : "normal";
  }),
  filter = computed(() => locationState.value.params.get("state") || "");
const query = useQuery({
  enabled: sessionEnabled,
  queryKey: ["sources"],
  queryFn: () => request<{ items: Source[] }>("/sources"),
  refetchInterval: (q) =>
    q.state.data?.items.some(
      (source) => source.probe_status || loginOpen(source),
    )
      ? 1000
      : 10000,
});
function loginOpen(source: Source) {
  return source.login_state === "open" || source.login_state === "opening";
}
const pendingLogin = ref(false);
async function login(source: Source) {
  if (pendingLogin.value) return;
  pendingLogin.value = true;
  try {
    await request(`/sources/${source.id}/login`, {
      method: loginOpen(source) ? "DELETE" : "POST",
    });
    await query.refetch();
  } catch (e) {
    toast.failed("来源登录", e);
  } finally {
    pendingLogin.value = false;
  }
}
watch(
  () => query.data.value?.items,
  (items, previous) => {
    for (const s of items || []) {
      if (!previous?.some((old) => old.id === s.id && loginOpen(old))) continue;
      if (s.login_state === "saved")
        toast.success(s.id + " 的凭据已保存，可检测样本。");
      if (s.login_state === "failed")
        toast.error(
          s.id + " 的登录窗口无法完成操作，请检查 WebView2 Runtime。",
        );
      if (s.login_state === "expired")
        toast.info(s.id + " 的登录窗口已超时，原凭据未变更。");
    }
  },
);
const selectedId = ref(""),
  sample = ref(""),
  probing = ref(new Set<string>()),
  batchProbe = ref<{
    label: string;
    completed: number;
    total: number;
  }>(),
  now = ref(Math.floor(Date.now() / 1000));
const clock = setInterval(
  () => (now.value = Math.floor(Date.now() / 1000)),
  1000,
);
onUnmounted(() => clearInterval(clock));
const {
  query: config,
  saving,
  order,
  toggle,
  move,
  saveOption,
} = useSourceSettings(type);
const editor = ref<Source>();
const rank = (id: string) => order.value.indexOf(id) + 1;
const enabledIds = computed(() => {
  const settings = config.data.value?.settings;
  return new Set([
    ...(settings?.sources || []),
    ...(settings?.source_orders?.cid || []),
    ...(settings?.source_orders?.fc2 || []),
    ...(settings?.source_orders?.getchu || []),
    ...(settings?.source_orders?.gyutto || []),
  ]);
});
const probeableSources = computed(() =>
  (query.data.value?.items || []).filter(
    (source) => source.capabilities.probe,
  ),
);
async function probeBatch(enabledOnly: boolean) {
  if (batchProbe.value) return;
  const targets = probeableSources.value.filter(
    (source) =>
      (!enabledOnly || enabledIds.value.has(source.id)) &&
      !source.probe_status &&
      source.cooldown_until <= now.value,
  );
  if (!targets.length) {
    toast.info(
      enabledOnly ? "当前没有可检测的已启用来源。" : "当前没有可检测的来源。",
    );
    return;
  }

  batchProbe.value = {
    label: enabledOnly ? "检测启用" : "检测全部",
    completed: 0,
    total: targets.length,
  };
  const failures: string[] = [];
  for (const source of targets) {
    const probingNow = new Set(probing.value).add(source.id);
    probing.value = probingNow;
    try {
      await submit(
        {
          kind: "probe",
          source: source.id,
          identifier: source.capabilities.probe,
        },
        newIntentKey(),
      );
    } catch {
      failures.push(source.id);
    } finally {
      const next = new Set(probing.value);
      next.delete(source.id);
      probing.value = next;
      if (batchProbe.value) batchProbe.value.completed++;
    }
  }
  const submitted = targets.length - failures.length;
  batchProbe.value = undefined;
  await cache.invalidateQueries({ queryKey: ["sources"] });
  if (failures.length) {
    toast.warning(
      `已提交 ${submitted}/${targets.length} 个来源检测。提交失败：${failures.join("、")}。`,
    );
  } else {
    toast.info(`已提交 ${submitted} 个来源检测。`);
  }
}
const search = ref("");
const visible = computed(() =>
  (query.data.value?.items || [])
    .filter((item) => {
      const kinds = item.capabilities.identifier_types;
      return (
        item.id.toLowerCase().includes(search.value.trim().toLowerCase()) &&
        (kinds.includes(type.value) ||
          (type.value === "cid" && kinds.includes("normal")) ||
          rank(item.id) > 0) &&
        (!filter.value ||
          (filter.value === "enabled" && rank(item.id) > 0) ||
          (filter.value === "attention" &&
            !["ok", "not_found", "not_applicable", "unverified"].includes(
              item.status,
            )))
      );
    })
    .sort((a, b) => (rank(a.id) || Infinity) - (rank(b.id) || Infinity)),
);
const dragging = ref(""),
  over = ref("");
let pointer: number | undefined,
  scrollFrame = 0,
  edgeSpeed = 0,
  x = 0,
  y = 0;
function scrollWhileDragging(time: number, previous = time - 16) {
  scrollFrame = 0;
  if (!edgeSpeed || pointer === undefined) return;
  (desktopScrollArea() ?? window).scrollBy(
    0,
    edgeSpeed * Math.min(32, time - previous),
  );
  over.value = targetAt(x, y);
  scrollFrame = requestAnimationFrame((next) =>
    scrollWhileDragging(next, time),
  );
}
onUnmounted(cancelDrag);
function cancelDrag() {
  cancelAnimationFrame(scrollFrame);
  scrollFrame = 0;
  edgeSpeed = 0;
  dragging.value = "";
  over.value = "";
  pointer = undefined;
}
watch([type, filter, search], () => {
  cancelDrag();
  selectedId.value = "";
});
function beginDrag(e: PointerEvent, id: string) {
  if (!e.isPrimary || e.button !== 0 || saving.value || !rank(id)) return;
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  dragging.value = id;
  pointer = e.pointerId;
}
function targetAt(x: number, y: number) {
  const id = document
    .elementFromPoint(x, y)
    ?.closest<HTMLElement>("[data-source-row]")?.dataset.sourceRow;
  return id && rank(id) ? id : "";
}
function dragOver(e: PointerEvent) {
  if (e.pointerId !== pointer) return;
  x = e.clientX;
  y = e.clientY;
  over.value = targetAt(x, y);
  const edge = 56;
  const bounds = desktopScrollArea()?.getBoundingClientRect();
  edgeSpeed =
    0.65 *
    (Math.max(0, 1 - ((bounds?.bottom ?? window.innerHeight) - y) / edge) -
      Math.max(0, 1 - (y - (bounds?.top ?? 0)) / edge));
  if (edgeSpeed && !scrollFrame)
    scrollFrame = requestAnimationFrame(scrollWhileDragging);
}
function finishDrag(e: PointerEvent) {
  if (e.pointerId !== pointer) return;
  const id = dragging.value,
    target = targetAt(e.clientX, e.clientY);
  cancelDrag();
  if (target) void move(id, target);
}
function nudge(id: string, direction: number) {
  const enabled = visible.value.filter((s) => rank(s.id));
  const target = enabled[enabled.findIndex((s) => s.id === id) + direction];
  if (target) void move(id, target.id);
}
const acceptance = (value: string) =>
  (
    ({
      unverified: "尚未完成实站验收",
      captured: "有响应样本",
      usable: "具备验证证据",
      blocked: "访问受限",
      unsupported: "暂不支持",
    }) as Record<string, string>
  )[value] || value;
function change(values: Record<string, string>) {
  const params = new URLSearchParams(locationState.value.params);
  for (const [key, value] of Object.entries(values))
    value ? params.set(key, value) : params.delete(key);
  void navigate("/sources?" + params);
}
function toggleDetails(source: Source) {
  if (selectedId.value === source.id) {
    selectedId.value = "";
    return;
  }
  selectedId.value = source.id;
  sample.value = source.capabilities.probe;
}
function closeDetails(source: Source) {
  selectedId.value = "";
  document.getElementById(`source-toggle-${source.id}`)?.focus();
}
const keys = new Map<string, string>();
function probeCaption(source: Source) {
  if (probing.value.has(source.id)) return "正在提交…";
  if (source.probe_status === "queued") return "等待检测";
  if (source.probe_status === "running") return "检测中";
  return undefined;
}
const timeFormat = new Intl.DateTimeFormat("zh-CN", {
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});
const typeLabel = (k: string) => groups[k as Group] || k;
const observed = (source: Source) =>
  source.observed_at ? timeFormat.format(source.observed_at * 1000) : "";
async function probe(
  source: Source,
  identifier = source.capabilities.probe,
  openJob = false,
) {
  if (!identifier.trim() || probeCaption(source)) return;
  const origin=location.hash;
  probing.value = new Set(probing.value).add(source.id);
  const intent = source.id + ":" + identifier.trim();
  const key = keys.get(intent) || newIntentKey();
  keys.set(intent, key);
  try {
    const job = await submit(
      { kind: "probe", source: source.id, identifier: identifier.trim() },
      key,
    );
    keys.delete(intent);
    toast.info(`${source.id} 的样本检测已提交。`);
    await cache.invalidateQueries({ queryKey: ["sources"] });
    if (openJob && location.hash===origin) await navigate(`/jobs/${job.job_id}`);
  } catch (cause) {
    toast.failed("提交来源检测", cause);
  } finally {
    const next = new Set(probing.value);
    next.delete(source.id);
    probing.value = next;
  }
}
</script>
<template>
  <section>
    <div class="page-heading">
      <div>
        <h1>数据来源</h1>
      </div>
      <div class="source-batch-actions">
        <span v-if="batchProbe" role="status" aria-live="polite">
          已处理检测请求 {{ batchProbe.completed }}/{{ batchProbe.total }}
          <progress aria-label="提交检测请求" :value="batchProbe.completed" :max="batchProbe.total"/>
        </span>
        <button
          type="button"
          class="quiet"
          :disabled="
            !!batchProbe ||
            query.isPending.value ||
            config.isPending.value ||
            !probeableSources.length
          "
          @click="probeBatch(false)"
        >
          {{ batchProbe?.label === "检测全部" ? "正在检测…" : "检测全部" }}
        </button>
        <button
          type="button"
          class="primary"
          :disabled="
            !!batchProbe ||
            query.isPending.value ||
            config.isPending.value ||
            !probeableSources.some((source) => enabledIds.has(source.id))
          "
          @click="probeBatch(true)"
        >
          {{ batchProbe?.label === "检测启用" ? "正在检测…" : "检测启用" }}
        </button>
      </div>
    </div>
    <div class="browse-tools">
      <div class="filter-tabs source-types" role="group" aria-label="标识类型">
        <button
          v-for="(title, id) in groups"
          :key="id"
          :class="{ active: type === id }"
          :aria-pressed="type === id"
          @click="change({ type: id })"
        >
          {{ title }}
        </button>
      </div>
      <p v-if="type === 'cid'" class="muted small">
        CID 可识别出 DVD 标识时，还会按普通标识的顺序尝试其余已启用来源。
      </p>
      <div class="library-toolbar">
        <label class="inline-label"
          >显示范围<AppSelect
            :model-value="filter"
            @update:model-value="change({ state: String($event) })"
            label="显示范围"
            :options="[
              { value: '', label: '此类型全部来源' },
              { value: 'enabled', label: '当前类型已启用' },
              { value: 'attention', label: '需要关注' },
            ]" /></label
        ><span class="muted small"
          >{{ filter || search.trim() ? "显示 " : "共 " }}{{ visible.length }} 个来源 ·
          此类型已启用 {{ order.length }} 个</span
        >
        <SearchField v-model="search" label="搜索来源" />
      </div>
    </div>
    <p v-if="query.error.value" class="feedback error" role="alert">
      {{ query.error.value?.message }}
    </p>
    <p v-if="config.error.value" class="feedback error" role="alert">
      来源配置读取失败。<button @click="config.refetch()">重试</button>
    </p>
    <div
      v-if="query.isPending.value || config.isPending.value"
      class="skeleton-list"
    >
      <div v-for="n in 5" :key="n" />
    </div>
    <div v-else-if="!query.error.value && !visible.length" class="empty-state">
      <AppIcon name="sources" />
      <h2>当前范围没有来源</h2>
      <button v-if="filter || search" @click="search = ''; change({ state: '' })">显示全部</button>
    </div>
    <div v-else class="table-wrap source-table">
      <TransitionGroup name="source-order" tag="table">
        <thead key="heading">
          <tr>
            <th>
              <div class="source-identity column-labels">
                <span>优先级</span><span>数据来源</span><span>启用</span>
              </div>
            </th>
            <th>最近结果</th>
            <th>操作</th>
          </tr>
        </thead>
        <tbody v-for="source in visible" :key="source.id">
          <tr
            :data-source-row="source.id"
            :class="{
              'drag-origin': dragging === source.id,
              'insert-before':
                over === source.id && rank(dragging) > rank(source.id),
              'insert-after':
                over === source.id && rank(dragging) < rank(source.id),
            }"
          >
            <td>
              <div class="source-identity">
                <button
                  v-if="rank(source.id)"
                  type="button"
                  class="rank-handle"
                  :aria-label="`调整 ${source.id} 优先级，当前第 ${rank(source.id)} 位，使用上下方向键移动`"
                  title="拖动排序，或使用上下方向键"
                  :disabled="saving || !config.data.value"
                  @pointerdown="beginDrag($event, source.id)"
                  @pointermove="dragOver"
                  @pointerup="finishDrag"
                  @lostpointercapture="cancelDrag"
                  @pointercancel="cancelDrag"
                  @keydown.esc="cancelDrag"
                  @keydown.up.prevent="nudge(source.id, -1)"
                  @keydown.down.prevent="nudge(source.id, 1)"
                >
                  <svg
                    aria-hidden="true"
                    width="8"
                    height="14"
                    viewBox="0 0 8 14"
                    fill="currentColor"
                  >
                    <circle
                      v-for="n in 6"
                      :key="n"
                      :cx="n % 2 ? 2 : 6"
                      :cy="2 + Math.floor((n - 1) / 2) * 5"
                      r="1.15"
                    />
                  </svg>
                  {{ String(rank(source.id)).padStart(2, "0") }}
                </button>
                <span v-else class="no-rank" aria-label="未参与排序">—</span>
                <div class="source-name">
                  <strong>{{ source.id }}</strong>
                  <small
                    v-if="source.credentials_saved_at"
                    class="credential-status"
                    :title="
                      source.credentials_saved_at
                        ? new Date(
                            source.credentials_saved_at * 1000,
                          ).toLocaleString()
                        : undefined
                    "
                    >凭据已保存</small
                  >
                  <small v-if="loginOpen(source)" role="status"
                    >等待登录窗口</small
                  >
                  <small
                    v-else-if="source.login_state === 'failed'"
                    role="status"
                    >登录窗口未成功，请重试</small
                  >
                </div>
                <button
                  type="button"
                  role="switch"
                  class="source-switch"
                  :aria-label="`${groups[type]}启用 ${source.id}`"
                  :aria-checked="!!rank(source.id)"
                  :disabled="saving || !config.data.value"
                  @click="toggle(source.id)"
                >
                  <span aria-hidden="true" />
                </button>
              </div>
            </td>
            <td aria-live="polite">
              <div class="observation">
                <StatusBadge
                  :status="probeCaption(source) ? 'running' : source.status"
                  :caption="probeCaption(source)"
                /><time
                  v-if="!probeCaption(source) && source.observed_at"
                  :datetime="new Date(source.observed_at * 1000).toISOString()"
                  :title="new Date(source.observed_at * 1000).toLocaleString()"
                  >{{ observed(source) }}</time
                >
              </div>
              <progress v-if="probeCaption(source)" :aria-label="source.id+' 样本检测'" style="width:100%"/>
              <small v-if="source.cooldown_until > now"
                >{{ source.cooldown_until - now }} 秒后可再检测</small
              ><small
                v-if="
                  !probeCaption(source) &&
                  source.error &&
                  !(
                    source.status === 'not_found' &&
                    source.error === 'MovieNotFoundError: not_found'
                  )
                "
                class="source-error"
                >{{ source.error }}</small
              >
            </td>

            <td>
              <div class="row-actions">
                <button
                  v-if="source.login_available"
                  class="text-action"
                  :disabled="pendingLogin"
                  @click="login(source)"
                >
                  {{
                    loginOpen(source)
                      ? "取消登录"
                      : source.credentials_saved_at
                        ? "重新登录"
                        : "登录"
                  }}
                </button>
                <button
                  class="text-action"
                  :disabled="
                    !!probeCaption(source) ||
                    !!batchProbe ||
                    source.cooldown_until > now ||
                    !source.capabilities.probe
                  "
                  @click="probe(source)"
                >
                  {{ probeCaption(source) || "检测样本" }}</button
                ><button
                  class="text-action"
                  :id="`source-toggle-${source.id}`"
                  :aria-expanded="selectedId === source.id"
                  :aria-controls="
                    selectedId === source.id
                      ? `source-detail-${source.id}`
                      : undefined
                  "
                  @click="toggleDetails(source)"
                >
                  {{ selectedId === source.id ? "收起" : "详情" }}
                </button>
                <button
                  class="icon-button"
                  :aria-label="`${source.id} 设置`"
                  title="来源设置"
                  :disabled="saving || !config.data.value"
                  @click="editor = source"
                >
                  <AppIcon name="settings" />
                </button>
              </div>
            </td>
          </tr>
          <tr
            v-if="selectedId === source.id"
            :id="`source-detail-${source.id}`"
          >
            <td colspan="3" class="source-detail-cell">
              <section class="source-detail">
                <div class="section-heading">
                  <h2 class="mono">{{ source.id }}</h2>
                  <button
                    class="icon-button"
                    aria-label="关闭来源详情"
                    @click="closeDetails(source)"
                  >
                    <AppIcon name="close" />
                  </button>
                </div>
                <div class="form-grid">
                  <div>
                    <h3>能力与验证</h3>
                    <p class="muted small">
                      {{ acceptance(source.capabilities.acceptance) }}
                    </p>
                    <p>
                      {{
                        source.capabilities.identifier_types
                          .map(typeLabel)
                          .join(" / ")
                      }}
                    </p>
                    <p class="muted small">
                      字段：{{ source.capabilities.fields.join("、") }}
                    </p>
                    <p
                      v-if="source.capabilities.extra_requests"
                      class="muted small"
                    >
                      支持可选额外请求
                    </p>
                  </div>
                  <div
                    v-if="
                      !probeCaption(source) &&
                      sourceNextStep(source.status, source.error || '')
                    "
                  >
                    <h3>处理建议</h3>
                    <p>
                      {{ sourceNextStep(source.status, source.error || "") }}
                    </p>
                  </div>
                </div>
                <form
                  class="source-probe-form"
                  @submit.prevent="probe(source, sample, true)"
                >
                  <label
                    >检测样本标识<input
                      v-model="sample"
                      required
                      maxlength="100" /></label
                  ><button
                    class="primary"
                    :disabled="
                      !!probeCaption(source) ||
                      !!batchProbe ||
                      source.cooldown_until > now ||
                      !sample.trim()
                    "
                  >
                    提交此样本检测
                  </button>
                </form>
              </section>
            </td>
          </tr>
        </tbody>
      </TransitionGroup>
    </div>
    <SourceSettingsDialog
      v-if="editor && config.data.value"
      :source="
        query.data.value?.items.find((s) => s.id === editor?.id) || editor
      "
      @credentials="query.refetch()"
      :snapshot="config.data.value"
      :save-option="saveOption"
      @close="editor = undefined"
    />
  </section>
</template>

<style scoped>
.source-batch-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  margin-inline-start: auto;
  flex-wrap: wrap;
}
.source-table {
  --rank-width: 3.1rem;
  --toggle-width: 2.75rem;
}
.source-table table {
  border-spacing: 0;
}
.source-table th:first-child {
  width: clamp(220px, 29vw, 360px);
  min-width: 220px;
}
.source-table th:last-child {
  /* Shrink to the widest complete toolbar. The result column takes the rest. */
  width: 1%;
  text-align: end;
}
.source-table th,
.source-table td {
  padding-inline: clamp(10px, 1.25vw, 20px);
}
.source-table tbody:not(:last-child) tr:last-child td {
  border-bottom: 1px solid var(--border);
}
.source-table .row-actions {
  width: max-content;
  margin-inline-start: auto;
  align-items: center;
  flex-wrap: nowrap;
  gap: var(--space-3);
}
.source-table .row-actions .icon-button {
  border-color: transparent;
  background: transparent;
  color: var(--muted);
}
.source-table .row-actions .icon-button:hover {
  background: var(--selected);
  color: var(--accent);
}
.source-identity {
  display: grid;
  grid-template-columns: var(--rank-width) minmax(0, 1fr) var(--toggle-width);
  gap: var(--space-4);
  align-items: center;
}
.column-labels span:last-child {
  text-align: center;
}
.source-name strong {
  display: block;
  font: 600 var(--text-md)/1.35 var(--font-ui);
  overflow-wrap: anywhere;
}
.source-name small,
.observation time {
  font: 400 var(--text-xs)/1.5 var(--font-ui);
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
.source-name small {
  display: block;
  margin-top: 2px;
}
.rank-handle,
.no-rank {
  font: 500 var(--text-mono)/1 var(--font-mono);
  font-variant-numeric: tabular-nums;
  color: var(--muted);
}
button.rank-handle {
  cursor: grab;
  touch-action: none;
  user-select: none;
  gap: 6px;
  padding: 0;
  border: 0;
  background: transparent;
  justify-content: flex-start;
}
.rank-handle svg {
  opacity: 0.6;
}
button.rank-handle:hover:not(:disabled),
button.rank-handle:focus-visible {
  color: var(--text);
  background: var(--subtle);
}
button.rank-handle:active:not(:disabled) {
  cursor: grabbing;
}
.no-rank {
  padding-left: 14px;
}
.source-table tr.drag-origin {
  background: var(--selected);
}
.insert-before td {
  box-shadow: inset 0 2px var(--accent);
}
.insert-after td {
  box-shadow: inset 0 -2px var(--accent);
}
.observation {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 2px var(--space-4);
}
.observation :deep(.status-badge) {
  padding-inline: 0;
  background: transparent;
}
.observation time {
  white-space: nowrap;
}
.source-error {
  max-width: 68ch;
  overflow-wrap: anywhere;
}
button.source-switch,
button.source-switch:hover:not(:disabled) {
  border: 0;
  padding: 0;
  background: transparent;
  min-width: var(--toggle-width);
  min-height: var(--control-h);
}
.source-switch span {
  display: flex;
  align-items: center;
  width: 30px;
  height: 18px;
  box-sizing: border-box;
  border-radius: 12px;
  border: 1px solid var(--control-border);
  background: var(--subtle);
  padding: 2px;
  transition:
    background-color 150ms,
    border-color 150ms;
}
.source-switch span::before {
  content: "";
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: var(--muted);
  transition:
    transform var(--duration-normal) var(--ease-standard),
    background-color 150ms;
}
.source-switch[aria-checked="true"] span {
  background: color-mix(in srgb, var(--foreground-link) 75%, var(--text));
  border-color: transparent;
}
.source-switch[aria-checked="true"] span::before {
  transform: translateX(12px);
  background: var(--surface);
}
.source-order-move {
  transition: transform var(--duration-normal) var(--ease-standard);
}
@media (max-width: 650px) {
  .source-table table,
  .source-table tbody {
    display: block;
  }
  .source-table thead {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
  .source-table tbody {
    padding: var(--space-4);
    border-bottom: 1px solid var(--border);
  }
  .source-table tbody:last-child {
    border: 0;
  }
  .source-table tr[data-source-row] {
    display: grid;
    grid-template-columns: 1fr;
    row-gap: var(--space-2);
  }
  .source-table tr[data-source-row] td,
  .source-table tbody:not(:last-child) tr:last-child td {
    height: auto;
    border: 0;
    padding: 0;
  }
  .source-table .source-identity {
    gap: var(--space-3);
  }
  .source-table .rank-handle,
  .source-table .source-switch {
    min-height: 44px;
  }
  .source-table tr[data-source-row] td:nth-child(2),
  .source-table .row-actions {
    margin-left: calc(var(--rank-width) + var(--space-3));
  }
  .source-table .row-actions {
    width: auto;
    flex-wrap: wrap;
    justify-content: flex-start;
    gap: var(--space-4);
  }
  .source-table tr:not([data-source-row]),
  .source-detail-cell {
    display: block;
    height: auto;
  }
  .insert-before td,
  .insert-after td {
    box-shadow: none;
  }
  .insert-before {
    box-shadow: 0 -2px var(--accent);
  }
  .insert-after {
    box-shadow: 0 2px var(--accent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .source-order-move,
  .source-switch span,
  .source-switch span::before {
    transition: none;
  }
}
</style>
