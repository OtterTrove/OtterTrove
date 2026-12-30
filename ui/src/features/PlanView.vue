<script setup lang="ts">
import JobProgress from "../components/JobProgress.vue";
import PlanDestination from "./PlanDestination.vue";
import PlanResetButton from "./PlanResetButton.vue";
import { submitPlan, type PlanJournal } from "../planApproval";
import {newIntentKey} from "../intent";
import { taskResultJson } from "../sourceDiagnostic";

import { useToast } from "../toast";
const toast = useToast();
import { useSessionEnabled } from "../session";
const sessionEnabled = useSessionEnabled();
import { computed, ref, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  label,
  ApiError,
  type Plan,
  type Detail,
  type Settings,
  type Job,
  type Page,
} from "../api";
import { locationState, navigate } from "../navigation";
import { modeLabels, organizeActions, organizeErrorText, organizeWasStopped, operationLabels, bytes, displayPath, formatDate, fileName, planObject } from "../domain";
import AppIcon from "../components/AppIcon.vue";
import StatusBadge from "../components/StatusBadge.vue";
const props = defineProps<{ id: string }>(),
  cache = useQueryClient();
const busy = ref(""),
  resetting = ref(false),
  error = ref(""),
  uncertain = ref(false),
  submitKey = ref(newIntentKey());
const query = useQuery({
    enabled: sessionEnabled,
    queryKey: computed(() => ["plan", props.id]),
    queryFn: () => request<Plan>(`/plans/${props.id}`),
  }),
  plan = computed(() => query.data.value);
const copySpace = computed(() => {
  const current = plan.value;
  if (!current) return 0;
  const nativeTargets = new Set(current.native_move_targets);
  return current.operations.reduce((sum, operation) => nativeTargets.has(operation.target) ? sum : sum + operation.size, 0);
});
const media = useQuery({
  queryKey: computed(() => ["detail", plan.value?.media_id]),
  queryFn: () => request<Detail>(`/media/${plan.value!.media_id}`),
  enabled: computed(() => sessionEnabled.value && !!plan.value),
});
const settings = useQuery({
  enabled: sessionEnabled,
  queryKey: ["settings"],
  queryFn: () => request<{ revision: number; settings: Settings }>("/settings"),
});
const jobs = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => ["plan-jobs", props.id]),
  queryFn: () =>
    request<Page<Job>>(
      `/jobs?plan_id=${encodeURIComponent(props.id)}&limit=50`,
    ),
  refetchInterval: 5000,
});
const journal = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => ["plan-journal", props.id]),
  queryFn: () => request<PlanJournal>(`/plans/${props.id}/journal`),
  refetchInterval: 5000,
});
const activeJob = computed(() =>
  jobs.data.value?.items.find((job) =>
    ["running", "queued"].includes(job.status),
  ),
);
const isStale = computed(
  () =>
    !!plan.value &&
    ["draft", "confirmed"].includes(plan.value.status) &&
    ((!!media.data.value &&
      media.data.value.media.revision !== plan.value.media_revision) ||
      (!!settings.data.value &&
        settings.data.value.revision !== plan.value.config_revision)),
);
const canExecute = computed(
  () =>
    !!plan.value &&
    ["draft", "confirmed", "needs_attention"].includes(plan.value.status) &&
    !isStale.value &&
    !plan.value.conflicts.length &&
    !activeJob.value &&
    !jobs.isPending.value &&
    !jobs.error.value &&
    !busy.value &&
    !resetting.value &&
    !!media.data.value &&
    !media.error.value &&
    !!settings.data.value &&
    !settings.error.value,
);
const canAbandon = computed(
  () =>
    !!plan.value &&
    plan.value.status === "draft" &&
    !activeJob.value &&
    !!jobs.data.value &&
    !jobs.error.value &&
    !!journal.data.value &&
    !journal.error.value &&
    !journal.data.value.operations.length,
);
const latestJob = computed(() => jobs.data.value?.items[0]);
const targetName = computed(() =>
  latestJob.value?.target_names?.[props.id] ||
  planObject(plan.value, media.data.value?.media.identifier),
);
function journalDetail(detail: unknown) {
  if (!detail || typeof detail !== "object") return "";
  // Asset workers record their private staging path alongside the source evidence.
  const { path, ...evidence } = detail as Record<string, unknown>;
  const json = taskResultJson(evidence);
  return json === "{}" ? "" : json;
}
const resumeLabel = computed(() => {
  switch (plan.value?.mode) {
    case "move": return "继续移动";
    case "copy": return "继续复制";
    case "hardlink": return "继续创建硬链接";
    case "metadata_only": return "继续写入资料";
    default: return "继续原任务";
  }
});
watch(
  () => props.id,
  () => {
    error.value = "";
    uncertain.value = false;
    submitKey.value = newIntentKey();
  },
);
async function execute() {
  const jobPlan = plan.value;
  if (!jobPlan || !canExecute.value) return;
  busy.value = "execute";
  error.value = "";
  try {
    const job = await submitPlan(jobPlan, submitKey.value, (confirmed) => {
      cache.setQueryData(["plan", confirmed.id], confirmed);
    });
    uncertain.value = false;
    const action = organizeActions[jobPlan.mode] || "整理文件";
    toast.info(`${action}的任务已加入队列，可查看进度。`);
    await cache.invalidateQueries();
    if (locationState.value.page === "plan" && locationState.value.id === jobPlan.id)
      await navigate(`/jobs/${job.job_id}`);
  } catch (cause) {
    uncertain.value = !(cause instanceof ApiError);
    if (uncertain.value || (cause instanceof ApiError && cause.status === 409))
      error.value = cause instanceof Error ? cause.message : String(cause);
    else toast.failed("提交整理任务", cause);
    await jobs.refetch();
    await query.refetch();
  } finally {
    busy.value = "";
  }
}
async function abandon() {
  busy.value = "abandon";
  error.value = "";
  try {
    const id=props.id;
    const result = await request<Plan>(`/plans/${id}/abandon`, {
      method: "POST",
    });
    cache.setQueryData(["plan", id], result);
    toast.success("这次整理已作废。");
    await cache.invalidateQueries();
  } catch (cause) {
    toast.failed("作废计划", cause);
  } finally {
    busy.value = "";
  }
}
async function regenerate() {
  const previous = plan.value;
  if (!previous || busy.value) return;
  busy.value = "regenerate";
  error.value = "";
  try {
    const result = await request<Plan>(`/media/${previous.media_id}/plans`, {
      method: "POST",
    });
    await cache.invalidateQueries();
    if(locationState.value.page==="plan" && locationState.value.id===previous.id) await navigate(`/plans/${result.id}`);
    else toast.success("新的整理预览已生成，可在审阅页查看。");
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = "";
  }
}
</script>
<template>
  <section>
    <div class="page-heading">
      <div>
        <button
          v-if="plan"
          class="breadcrumb-back text-action"
          @click="navigate(`/media/${plan.media_id}/review?section=plans`)"
        >
          <AppIcon name="back" />返回媒体审阅
        </button>
        <h1>文件整理详情</h1>
        <p v-if="targetName" class="path">{{ targetName }}</p>
      </div>
      <StatusBadge v-if="plan" :status="plan.status" />
    </div>
    <progress v-if="busy && !activeJob" aria-label="正在处理整理请求" />
    <div v-if="error || query.error.value" class="feedback error" role="alert">
      <span>{{ error || query.error.value?.message }}</span
      ><button v-if="query.error.value" @click="query.refetch()">
        重试读取
      </button>
    </div>
    <div v-if="query.isPending.value" class="skeleton-list">
      <div v-for="n in 4" :key="n" />
    </div>
    <template v-if="plan"
      ><div v-if="isStale" class="feedback warning">
        <AppIcon name="warning" /><span
          >资料或设置有变化，旧计划已失效。重新预览可查看当前整理方式和目标。</span
        ><button v-if="plan.status === 'draft'" :disabled="!!busy" @click="regenerate">重新预览</button>
        <PlanResetButton v-else :plan="plan" :disabled="!!busy" @busy="resetting = $event" />
      </div>
      <section v-if="plan.status === 'needs_attention' && !activeJob" class="plan-confirmation recovery-actions">
        <h2>{{ latestJob?.cancel_requested ? "整理已取消" : "整理未完成" }}</h2>
        <p>继续原任务会使用原来的整理方式。{{ modeLabels[plan.mode] }}。</p>
        <p v-if="latestJob?.error && !organizeWasStopped(latestJob.error)">{{ organizeErrorText(latestJob.error) }}</p>
        <p v-if="settings.data.value && settings.data.value.settings.mode !== plan.mode">
          当前设置为{{ modeLabels[settings.data.value.settings.mode] }}。
        </p>
        <div class="heading-actions">
          <button class="primary" :disabled="!canExecute" @click="execute">{{ busy === "execute" ? "正在提交…" : resumeLabel }}</button>
          <PlanResetButton :plan="plan" :disabled="!!busy" @busy="resetting = $event" />
        </div>
      </section>
      <div v-if="activeJob" class="feedback">
        <StatusBadge :status="activeJob.status" />
        <span>{{ activeJob.kind === "reset_organize" ? "重置整理" : organizeActions[plan.mode] || "整理文件" }}</span>
        <button @click="navigate(`/jobs/${activeJob.id}`)">查看进度</button>
      </div>
      <JobProgress v-if="activeJob" :job="activeJob" />
      <div v-if="uncertain" class="feedback warning" role="alert">
        <span
          >请求结果尚未确认。请先查看关联任务；重试将继续使用同一提交编号，避免重复提交。</span
        ><button
          @click="
            jobs.refetch();
            query.refetch();
          "
        >
          核对任务状态
        </button>
      </div>
      <ul v-if="plan.conflicts.length" class="feedback error list-notice">
        <li v-for="conflict in plan.conflicts" :key="conflict">
          {{ conflict }}
        </li>
      </ul>
      <PlanDestination v-if="plan.destination" :destination="plan.destination" />
      <ul v-if="plan.warnings?.length" class="feedback warning list-notice">
        <li v-for="warning in plan.warnings" :key="warning">{{ warning }}</li>
      </ul>
      <div class="plan-summary">
        <div>
          <small>整理方式</small
          ><strong>{{ modeLabels[plan.mode] || plan.mode }}</strong>
        </div>
        <div>
          <small>媒体空间需求</small
          ><strong>{{ bytes(copySpace) }}</strong
          ><span class="small muted">另需图片及临时空间</span>
        </div>
        <div>
          <small>目标剩余空间</small><strong>未检查</strong
          ><span class="small muted">不会把估算视为可用空间</span>
        </div>
      </div>
      <div class="section-heading">
        <h2>源文件与目标文件</h2>
        <span class="muted small"
          >{{ plan.operations.length }} 项</span
        >
      </div>
      <p v-if="!plan.operations.length" class="empty-state">这份计划没有文件操作。</p>
      <div v-else class="table-wrap impact-table">
        <table>
          <thead>
            <tr>
              <th>对象 / 动作</th>
              <th>源文件 / 信息来源</th>
              <th>目标文件</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(operation, index) in plan.operations" :key="index">
              <td>
                <strong>{{
                  operationLabels[operation.kind] || operation.kind
                }}</strong
                ><small
                  >{{
                    operation.source
                      ? plan.mode === "move"
                        ? plan.native_move_targets?.includes(operation.target) ? "同卷移动" : "移动"
                        : plan.mode === "hardlink"
                          ? "硬链接"
                          : "复制"
                      : "生成"
                  }}
                  ·
                  {{ operation.optional ? "可选，失败可跳过" : "必需" }}</small
                ><span v-if="operation.size" class="muted small">{{
                  bytes(operation.size)
                }}</span>
              </td>
              <td class="path-cell">
                <p v-if="operation.source" class="path">
                  {{ displayPath(operation.source) }}
                </p>
                <p v-else class="muted">
                  {{
                    operation.kind === "nfo"
                      ? "使用已确认信息"
                      : operation.kind === "poster_copy" ? "复制本计划生成的竖版封面" : "按图片候选尝试"
                  }}
                </p>
                <details v-if="operation.candidates?.length">
                  <summary>
                    图片候选 · {{ operation.candidates.length }}
                  </summary>
                  <p
                    v-for="candidate in operation.candidates"
                    :key="candidate.url"
                    class="path small"
                  >
                    {{ candidate.source_id || "人工指定" }} ·
                    {{ candidate.url }}
                  </p>
                </details>
              </td>
              <td class="path-cell">
                <p class="path">{{ displayPath(operation.target) }}</p>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div class="plan-confirmation" :class="{ 'move-confirmation': plan.mode === 'move' }">
        <strong>{{
          plan.mode === "move"
            ? "目标提交并核对后会删除源文件。"
            : plan.mode === "hardlink"
              ? "源和目标共享底层数据，修改内容会相互影响。"
              : plan.mode === "metadata_only"
                ? "视频保持原位，只写入信息与图片。"
                : "本次复制保留源文件。"
        }}</strong>
        <p>中断执行不会自动撤销已完成的文件操作。</p>
        <div v-if="!activeJob && plan.status !== 'needs_attention' && !isStale" class="heading-actions">
          <button
            v-if="
              ['draft', 'confirmed'].includes(plan.status)
            "
            class="primary"
            :disabled="!canExecute"
            @click="execute"
          >
            {{
              busy === "execute"
                ? "正在提交整理…"
                : uncertain
                  ? "核实并重试同一提交"
                  : organizeActions[plan.mode] || "开始整理"
            }}</button
          ><button v-if="canAbandon && !isStale" class="danger" :disabled="!!busy" @click="abandon">
            作废此计划</button
          >
          <PlanResetButton v-if="plan.status === 'confirmed'" :plan="plan" :disabled="!!busy" @busy="resetting = $event" />
          <button
            v-if="plan.status === 'abandoned'"
            :disabled="!!busy"
            @click="regenerate()"
          >
            重新预览
          </button>
        </div>
        <p
          v-if="jobs.error.value || media.error.value || settings.error.value"
          class="text-danger small"
        >
          关联状态读取失败，请重新读取后操作：{{
            jobs.error.value?.message ||
            media.error.value?.message ||
            settings.error.value?.message
          }}
          <button
            class="text-action"
            @click="
              jobs.refetch();
              media.refetch();
              settings.refetch();
            "
          >
            重试读取
          </button>
        </p>
      </div>
      <section class="section-block">
        <div class="section-heading">
          <h2>执行记录</h2>
          <span class="muted small">服务端操作日志，未重新探测当前文件</span>
        </div>
        <p v-if="journal.error.value" class="feedback error">
          {{ journal.error.value.message }}
        </p>
        <div v-if="journal.data.value?.operations.length" class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>步骤</th>
                <th>日志状态</th>
                <th>记录摘要</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="operation in journal.data.value.operations"
                :key="operation.position"
              >
                <td class="path">
                  {{ operation.position + 1 }} · {{ fileName(plan.operations[operation.position]?.target) || "未记录文件名" }}
                </td>
                <td><StatusBadge :status="operation.status" /></td>
                <td>
                  <span>{{ operation.digest ? "已记录校验值" : "未记录校验值" }}</span>
                  <details v-if="journalDetail(operation.detail)">
                    <summary>查看记录</summary>
                    <pre>{{ journalDetail(operation.detail) }}</pre>
                  </details>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <p v-else class="empty-note">
          尚无文件操作记录；生成草稿不会整理文件。
        </p>
        <details v-if="journal.data.value?.restore_checks.length">
          <summary>数据库恢复核对记录</summary>
          <p
            v-for="(check, index) in journal.data.value.restore_checks"
            :key="index"
          >
            步骤 {{ check.position + 1 }} · {{ formatDate(check.checked_at) }} ·
            {{ check.error || "该次核对无错误" }}
          </p>
        </details>
      </section>
      <section class="section-block">
        <div class="section-heading"><h2>关联任务</h2></div>
        <p v-if="!jobs.data.value?.items.length" class="empty-note">
          此计划尚无任务。
        </p>
        <article
          v-for="job in jobs.data.value?.items"
          :key="job.id"
          class="plan-history-row"
        >
          <span>{{ job.kind === "organize" ? organizeActions[plan.mode] || label(job.kind) : label(job.kind) }} · {{ formatDate(job.created_at) }}</span>
          <StatusBadge :status="job.status" /><button
            class="text-action"
            @click="navigate(`/jobs/${job.id}`)"
          >
            查看任务 <AppIcon name="arrow" />
          </button>
        </article></section
    ></template>
  </section>
</template>
