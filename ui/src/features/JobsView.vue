<script setup lang="ts">
import {
  sourceNextStep,
  taskResultJson,
} from "../sourceDiagnostic";
import JobProgress from "../components/JobProgress.vue";
import NfoReport from "./NfoReport.vue";
import PlanResetButton from "./PlanResetButton.vue";
import AppSelect from "../components/AppSelect.vue";
import { useToast } from "../toast";
const toast = useToast();
import { useSessionEnabled } from "../session";
const sessionEnabled = useSessionEnabled();
import { computed, ref } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  text,
  label,
  type Job,
  type Page,
  type Metadata,
  type Plan,
  type WorkDirectory,
} from "../api";
import { navigate, locationState } from "../navigation";
import { displayPath, formatDate, jobObject, modeLabels, organizeActions, organizeErrorText, organizeWasStopped } from "../domain";
import AppIcon from "../components/AppIcon.vue";
import StatusBadge from "../components/StatusBadge.vue";
const props = withDefaults(defineProps<{ id?: string }>(), { id: "" }),
  cache = useQueryClient();
const library = computed(() => locationState.value.params.get("library") || "");
const workDirectories = useQuery({
  enabled: computed(() => sessionEnabled.value && !!library.value),
  queryKey: ["work-directories"],
  queryFn: () => request<WorkDirectory[]>("/work-directories"),
});
const status = computed(() => locationState.value.params.get("status") || ""),
  kind = computed(() => locationState.value.params.get("kind") || ""),
  page = computed(() =>
    Math.max(
      0,
      Number.parseInt(locationState.value.params.get("page") || "0") || 0,
    ),
  );
const scopeName = computed(() =>
  workDirectories.data.value?.find((dir) => dir.id === library.value)?.name || "当前工作目录",
);
function jobsPath(id = "") {
  const query = locationState.value.params.toString();
  return (
    "/jobs" +
    (id ? "/" + encodeURIComponent(id) : "") +
    (query ? "?" + query : "")
  );
}
const jobs = useQuery({
  enabled: computed(() => sessionEnabled.value && !props.id),
  queryKey: computed(() => [
    "jobs",
    status.value,
    kind.value,
    page.value,
    library.value,
  ]),
  queryFn: () =>
    request<Page<Job>>(
      `/jobs?limit=50&offset=${page.value * 50}&status=${encodeURIComponent(status.value)}&kind=${encodeURIComponent(kind.value)}&library_id=${encodeURIComponent(library.value)}`,
    ),
  refetchInterval: 5000,
});
const detail = useQuery({
  queryKey: computed(() => ["job", props.id]),
  queryFn: () =>
    request<{
      job: Job;
      steps: { name: string; status: string; detail: Metadata }[];
    }>(`/jobs/${props.id}`),
  enabled: computed(() => sessionEnabled.value && !!props.id),
  refetchInterval: (q) =>
    !q.state.data || ["running", "queued"].includes(q.state.data.job.status)
      ? 3000
      : false,
});
const planId = computed(() => {
  const job = detail.data.value?.job;
  return job && ["organize", "reset_organize"].includes(job.kind)
    ? text((job.payload as Metadata).plan_id)
    : "";
});
const jobPlan = useQuery({
  queryKey: computed(() => ["plan", planId.value]),
  enabled: computed(() => sessionEnabled.value && !!planId.value),
  queryFn: () => request<Plan>(`/plans/${encodeURIComponent(planId.value)}`),
});
const isReset = computed(() => detail.data.value?.job.kind === "reset_organize");
const fileAction = computed(() => isReset.value ? "" : organizeActions[jobPlan.data.value?.mode ?? ""]);
const busy = ref(false);
const resetting = ref(false);
const stopped = computed(() => {
  const job = detail.data.value?.job;
  return job?.status === "needs_attention" && organizeWasStopped(job.error);
});
const wasReset = computed(() => !isReset.value && jobPlan.data.value?.status === "abandoned");
const result = computed(
  () => detail.data.value?.job.result as Metadata | null | undefined,
);
const organizeProgress = computed(() =>
  detail.data.value?.steps.find((step) => step.name === "organize:files")?.detail,
);
const timelineSteps = computed(() =>
  detail.data.value?.steps.filter((step) => step.name !== "organize:files") ?? [],
);
const isMapping=computed(()=>detail.data.value?.job.kind.endsWith("_nfo_mappings"));
const isRescrape = computed(() => detail.data.value?.job.kind === "rescrape_library");
interface RescrapeTarget {
  name: string;
  asset: "poster" | "nfo";
  done: boolean;
  changed: boolean;
  error?: string;
}
function rescrapeTargets(step: { detail: Metadata }): RescrapeTarget[] {
  return Array.isArray(step.detail.targets) ? step.detail.targets : [];
}
function attachmentStatus(target: RescrapeTarget, status: string) {
  if (target.error) return target.error;
  if (target.done) return target.changed ? "已更新" : "无需更新";
  return status === "running" ? "待处理" : "未完成";
}
const probeResult = computed(() => {
  const data = result.value;
  if (
    detail.data.value?.job.kind !== "probe" ||
    !data ||
    typeof data.status !== "string"
  )
    return;
  const error =
    typeof data.error === "string" ? data.error : "";
  return {
    status: data.status,
    source: text(data.source),
    error,
    help: sourceNextStep(data.status, error),
  };
});
function filter(values: Record<string, string | number>) {
  const params = new URLSearchParams(locationState.value.params);
  for (const [key, value] of Object.entries(values))
    value === "" ? params.delete(key) : params.set(key, String(value));
  if (!("page" in values)) params.delete("page");
  void navigate("/jobs?" + params);
}
async function act(action: "cancel" | "retry", job: Job) {
  busy.value = true;
  try {
    const response = await request<{ job_id?: string }>(
      `/jobs/${job.id}/${action}`,
      { method: "POST" },
    );
    toast.info(
      action === "cancel"
        ? "已请求取消，任务将在安全边界停止。"
        : job.kind === "rescrape_library"
          ? "已提交尚未完成的附件更新。"
          : "已请求按原配置重试，文件任务会先核对日志。",
    );
    await cache.invalidateQueries();
    if (locationState.value.page==="jobs" && locationState.value.id===job.id && response.job_id && response.job_id !== job.id)
      await navigate(jobsPath(response.job_id));
  } catch (cause) {
    toast.failed(action === "cancel" ? "请求取消任务" : "重试任务", cause);
  } finally {
    busy.value = false;
  }
}
const names = computed(() => detail.data.value?.job.target_names ?? {});
const reviewItems = computed(() => {
  const ids = (detail.data.value?.job.payload as Metadata | undefined)?.media_ids;
  return Array.isArray(ids) ? ids.map((id: string, i) => ({
    id, name: names.value[id] || `第 ${i + 1} 个条目`,
  })) : [];
});
const reviewNames = computed(() => new Map(reviewItems.value.map(item => [item.id, item.name])));
function stepName(name: string) {
  if (name === "scan:discover") return "遍历源目录";
  const job = detail.data.value?.job;
  if (job?.kind === "probe") return text((job.payload as Metadata).source) || "检测来源";
  const [id, source] = name.split(":");
  const target = reviewNames.value.get(id) || "原条目不可用";
  return source ? `${target} · ${source === "translation" ? "翻译" : source}` : target;
}
function warningText(value: unknown) {
  if (!value || typeof value !== "object") return text(value);
  const warning = value as Metadata;
  const target = names.value[text(warning.media_id)] || text(warning.path);
  return [target, text(warning.error) || taskResultJson(warning, names.value)].filter(Boolean).join(" · ");
}
const resultJson = computed(() => {
  if (!result.value || isMapping.value || isRescrape.value) return "";
  const { warnings, ...data } = result.value;
  const json = taskResultJson(data, names.value);
  return json === "{}" ? "" : json;
});
</script>
<template>
  <section>
    <div class="page-heading">
      <div>
        <button
          v-if="id"
          class="breadcrumb-back text-action"
          @click="navigate(jobsPath())"
        >
          <AppIcon name="back" />返回任务中心
        </button>
        <h1>{{ id ? "任务详情" : "任务中心" }}</h1>
      </div>
      <button
        :disabled="jobs.isFetching.value || detail.isFetching.value"
        @click="id ? detail.refetch() : jobs.refetch()"
      >
        <AppIcon name="refresh" />刷新状态
      </button>
    </div>
    <template v-if="id"
      ><p v-if="detail.error.value" class="feedback error" role="alert">
        {{ detail.error.value.message }}
      </p>
      <div v-if="detail.isPending.value" class="skeleton-list">
        <div v-for="n in 4" :key="n" />
      </div>
      <template v-if="detail.data.value"
        ><div class="job-detail-heading">
          <div>
            <StatusBadge
              :status="detail.data.value.job.status"
              :caption="
                detail.data.value.job.cancel_requested &&
                detail.data.value.job.status === 'running'
                  ? '正在停止文件操作'
                  : wasReset ? '已重置'
                    : stopped ? '已停止，待处理' : undefined
              "
            />
            <h2>
              {{ fileAction || label(detail.data.value.job.kind) }}
              · {{ jobObject(detail.data.value.job, jobPlan.data.value) }}
            </h2>
            <template v-if="jobPlan.data.value">
              <p v-if="!isReset">{{ modeLabels[jobPlan.data.value.mode] }}</p>
              <p class="path">
                {{ jobPlan.data.value.mode === "metadata_only" ? "写入位置" : "目标位置" }}
                <template v-if="jobPlan.data.value.destination?.library_name"> · {{ jobPlan.data.value.destination.library_name }}</template>
                <br />
                {{ displayPath(jobPlan.data.value.destination?.directory || jobPlan.data.value.operations[0]?.target) }}
              </p>
            </template>
            <p class="muted small">
              提交 {{ formatDate(detail.data.value.job.created_at) }} · 更新
              {{ formatDate(detail.data.value.job.updated_at) }}
            </p>
          </div>
          <div class="heading-actions">
            <button
              v-if="
                detail.data.value.job.status === 'queued' ||
                (detail.data.value.job.status === 'running' && !isReset)
              "
              :disabled="busy || resetting || detail.data.value.job.cancel_requested"
              @click="act('cancel', detail.data.value.job)"
            >
              {{
                detail.data.value.job.cancel_requested
                  ? "已请求取消"
                  : "请求取消"
              }}</button
            ><button
              v-if="
                ((!planId || isReset) && ['failed', 'needs_attention', 'cancelled'].includes(
                  detail.data.value.job.status,
                )) || ((isRescrape || isMapping || detail.data.value.job.kind === 'scrape') && detail.data.value.job.status === 'partially_completed')
              "
              :disabled="busy"
              @click="act('retry', detail.data.value.job)"
            >
              {{
                isRescrape
                    ? detail.data.value.job.status === "cancelled" ? "继续未完成的更新" : "重试失败项"
                  : "重试任务"
              }}
            </button>
            <button v-if="planId && detail.data.value.job.status === 'needs_attention' && !wasReset" class="primary"
              :disabled="resetting"
              @click="navigate(`/plans/${planId}`)">
              处理未完成的整理
            </button>
            <PlanResetButton
              v-if="!isReset && jobPlan.data.value && ['needs_attention', 'cancelled', 'failed'].includes(detail.data.value.job.status)"
              :plan="jobPlan.data.value" :disabled="busy"
              @busy="resetting = $event"
            />
            <button v-if="isReset && result?.preview_plan_id" class="primary" @click="navigate(`/plans/${text(result.preview_plan_id)}`)">
              查看新预览
            </button>
            <button v-if="(wasReset || (isReset && result?.media_id)) && jobPlan.data.value" @click="navigate(`/media/${jobPlan.data.value.media_id}/review`)">
              返回审阅
            </button>
          </div>
        </div>
        <p
          v-if="detail.data.value.job.error && !wasReset"
          class="feedback"
          :class="stopped ? 'warning' : 'error'"
          :role="stopped ? 'status' : 'alert'"
        >
          {{ organizeErrorText(detail.data.value.job.error) }}
        </p>
        <div
          v-if="detail.data.value.job.status === 'needs_attention' && !planId"
          class="feedback warning"
        >
          <AppIcon name="warning" /><span
            >存在未核对的执行结果。查看关联计划和操作日志；重试将由引擎按日志核对接续。</span
          >
        </div>
        <section
          v-if="probeResult"
          class="probe-result"
          aria-label="样本检测结果"
        >
          <div class="section-heading">
            <h3>
              样本检测结果
              <span class="mono muted">{{ probeResult.source }}</span>
            </h3>
            <StatusBadge :status="probeResult.status" />
          </div>
          <p v-if="probeResult.error" class="diagnosis">
            {{ probeResult.error }}
          </p>
          <p v-if="probeResult.help" class="muted">{{ probeResult.help }}</p>
          <button class="text-action" @click="navigate('/sources')">
            打开数据来源 <AppIcon name="arrow" />
          </button>
        </section>
        <p v-else-if="detail.data.value.job.kind === 'index_library' && result?.movies != null">已收录 {{ result.movies }} 部影片。</p>
        <p v-else-if="detail.data.value.job.kind === 'scan' && result?.files != null">
          已索引 {{ result.files }} 个文件
        </p>
        <p v-else-if="isRescrape && result?.succeeded != null">
          已处理 {{ result.succeeded }} 份附件
        </p>
        <p v-if="isReset && result?.media_id" class="context-note">整理已重置，可以重新整理文件。</p>
        <JobProgress :job="detail.data.value.job" :fallback="organizeProgress" />
        <div v-if="planId" class="context-note">
          <button class="text-action" @click="navigate(`/plans/${planId}`)">
            查看整理详情与文件记录 <AppIcon name="arrow" />
          </button>
        </div>
        <div v-if="reviewItems.length" class="task-media-links">
          <button
            v-for="item in reviewItems"
            :key="item.id"
            class="text-action"
            @click="navigate(`/media/${item.id}/review`)"
          >
            <span>审阅 {{ item.name }}</span> <AppIcon name="arrow" />
          </button>
        </div>
        <NfoReport v-if="isMapping" :job="detail.data.value.job" :key="id"/>
        <section v-else-if="timelineSteps.length" class="section-block">
          <div class="section-heading">
            <h2>{{ isRescrape ? "影片更新结果" : "任务步骤" }}<span v-if="timelineSteps.length" class="muted small"> · {{ timelineSteps.length }}</span></h2>
          </div>
          <ol class="job-timeline">
            <li v-for="step in timelineSteps" :key="step.name">
              <StatusBadge :status="step.status" />
              <div v-if="isRescrape">
                <h3>
                  <a v-if="step.detail.title && step.detail.title !== step.name" :href="`#/library/${step.name}`"
                    @click.prevent="navigate(`/library/${step.name}`)">{{ text(step.detail.title) }}</a>
                  <template v-else>影片不可用</template>
                </h3>
                <p v-if="step.detail.error" class="text-danger">{{ text(step.detail.error) }}</p>
                <ul v-if="rescrapeTargets(step).length" class="rescrape-results">
                  <li v-for="target in rescrapeTargets(step)" :key="target.name">
                    <span>{{ target.asset === "nfo" ? "NFO" : "海报" }} · {{ target.name }}</span>
                    <span :class="target.error ? 'text-danger' : 'muted'">
                      {{ attachmentStatus(target, step.status) }}
                    </span>
                  </li>
                </ul>
              </div>
              <div v-else>
                <h3>{{ stepName(step.name) }}</h3>
                <p v-if="step.name === 'scan:discover'" class="muted small">
                  已检查 {{ step.detail.entries }} 个目录项 ·
                  {{ step.detail.candidates }} 个候选文件
                </p>
                <p v-if="step.detail.error" class="text-danger">
                  {{ text(step.detail.error) }}
                </p>
                <details>
                  <summary>步骤数据</summary>
                  <pre>{{ taskResultJson(step.detail, names) }}</pre>
                </details>
              </div>
            </li>
          </ol>

        </section>
        <section v-if="result && !isRescrape && !isMapping && (resultJson || (Array.isArray(result.warnings) && result.warnings.length))" class="section-block">
          <h2>实际返回结果</h2>
          <div
            v-if="Array.isArray(result.warnings) && result.warnings.length"
            class="feedback warning list-notice"
          >
            <p v-for="(warning, index) in result.warnings" :key="index">
              {{ warningText(warning) }}
            </p>
          </div>
          <details v-if="resultJson">
            <summary>查看结果清单</summary>
            <pre>{{ resultJson }}</pre>
          </details>
        </section></template
      ></template
    >
    <template v-else
      ><div class="browse-tools">
        <div class="library-toolbar job-filters">
          <button
            v-if="library"
            :aria-label="'清除工作目录筛选：' + scopeName"
            :title="scopeName"
            class="quiet job-scope"
            @click="filter({ library: '' })"
          >
            <span>{{ scopeName }}</span>
            <AppIcon name="close" />
          </button>
          <label class="inline-label"
            >任务状态<AppSelect
              :model-value="status"
              @update:model-value="filter({ status: String($event) })"
              label="任务状态"
              :options="[
                { value: '', label: '全部状态' },
                ...[
                  'queued',
                  'running',
                  'failed',
                  'needs_attention',
                  'partially_completed',
                  'completed_with_warnings',
                  'succeeded',
                  'cancelled',
                ].map((value) => ({ value, label: label(value) })),
              ]" /></label
          ><label class="inline-label"
            >任务类型<AppSelect
              :model-value="kind"
              @update:model-value="filter({ kind: String($event) })"
              label="任务类型"
              :options="[
                { value: '', label: '全部类型' },
                ...['scan', 'index_library', 'rescrape_library', 'preview_nfo_mappings','apply_nfo_mappings', 'scrape', 'organize', 'reset_organize', 'probe'].map((value) => ({
                  value,
                  label: label(value),
                })),
              ]"
          /></label>
          <button v-if="kind || status" class="text-action" type="button" @click="filter({ status: '', kind: '' })">
            <AppIcon name="undo" />重置筛选
          </button>
        </div>
      </div>
      <p v-if="jobs.error.value" class="feedback error" role="alert">
        {{ jobs.error.value.message }}
        <button @click="jobs.refetch()">重试读取</button>
      </p>
      <div v-if="jobs.isPending.value" class="skeleton-list">
        <div v-for="n in 5" :key="n" />
      </div>
      <div
        v-else-if="!jobs.data.value?.total && !jobs.error.value"
        class="empty-state"
      >
        <AppIcon name="jobs" />
        <h2>当前范围没有任务</h2>
        <button v-if="status || kind || library" @click="navigate('/jobs')">查看全部任务</button>
        <button v-else @click="navigate('/media')">打开文件整理</button>
      </div>
      <div v-else class="table-wrap jobs-table">
        <table>
          <thead>
            <tr>
              <th>任务 / 对象</th>
              <th>状态</th>
              <th class="optional-column">更新时间</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(job, index) in jobs.data.value?.items" :key="job.id">
              <td>
                <strong>{{ label(job.kind) }}</strong>
                <small :id="`job-target-${index}`" class="job-target">{{ jobObject(job) }}</small>
                <JobProgress compact :job="job" />
              </td>
              <td>
                <StatusBadge
                  :status="job.status"
                  :caption="
                    job.cancel_requested && job.status === 'running'
                      ? '取消中'
                      : job.status === 'needs_attention' && organizeWasStopped(job.error)
                        ? '已停止，待处理'
                        : undefined
                  "
                />
              </td>
              <td class="optional-column muted small">
                {{ formatDate(job.updated_at) }}
              </td>
              <td>
                <button class="text-action" :aria-describedby="`job-target-${index}`" @click="navigate(jobsPath(job.id))">
                  查看详情 <AppIcon name="arrow" />
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-if="jobs.data.value && (page || jobs.data.value.total > 50)" class="pagination">
        <span
          >共 {{ jobs.data.value.total }} 项 · 第 {{ page + 1 }} /
          {{ Math.max(1, Math.ceil(jobs.data.value.total / 50)) }} 页</span
        >
        <div>
          <button :disabled="page === 0" @click="filter({ page: page - 1 })">
            上一页</button
          ><button
            :disabled="(page + 1) * 50 >= jobs.data.value.total"
            @click="filter({ page: page + 1 })"
          >
            下一页
          </button>
        </div>
      </div></template
    >
  </section>
</template>

<style scoped>
.jobs-table .status-badge,
.jobs-table .optional-column {
  white-space: nowrap;
  align-items: center;
}
.job-target {
  max-width: 42rem;
  word-break: break-all;
}
.job-target,
.list-notice,
.task-media-links span {
  overflow-wrap: anywhere;
}
.task-media-links button {
  max-width: 100%;
  text-align: start;
}
.job-scope {
  max-width: min(100%, 22rem);
  background: var(--selected);
  color: var(--foreground-link);
  overflow-wrap: anywhere;
}
.job-scope span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.job-filters .text-action {
  margin-inline-start: auto;
}
.job-filters .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
.job-detail-heading {
  padding: var(--panel-padding);
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  overflow-wrap: anywhere;
}
@media (max-width: 540px) {
  .job-filters .inline-label {
    flex-basis: 100%;
  }
}

.rescrape-results {
  margin: var(--space-2) 0 0;
  padding: 0;
}
.rescrape-results li {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  padding: var(--space-2) 0;
  overflow-wrap: anywhere;
  border: 0;
}
.rescrape-results li::before {
  content: none;
}
.job-timeline h3,
.job-timeline p {
  overflow-wrap: anywhere;
}
</style>
