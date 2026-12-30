<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { useQueryClient } from "@tanstack/vue-query";
import {
  ApiError,
  request,
  type Detail,
  type Media,
  type MediaItem,
  type Plan,
} from "../api";
import {
  displayPath,
  mediaTitle,
  mediaActivity,
  mediaStage,
  modeLabels,
  organizeActions,
  operationLabels,
  phaseReason,
} from "../domain";
import { newIntentKey } from "../intent";
import { navigate } from "../navigation";
import { submitPlan } from "../planApproval";
import { useSessionEnabled } from "../session";
import { useToast } from "../toast";

interface Row {
  media: Media | MediaItem;
  key: string;
  plan?: Plan;
  existingId?: string;
  blocked?: string;
  error?: string;
  jobId?: string;
}

let onSubmitted: ((id: string) => void) | undefined;
const minimized = ref(false);
const submitDone = ref(0);
const submitTotal = ref(0);
const done = computed(() =>
  stage.value === "submit" ? submitDone.value : rows.value.length,
);
const total = computed(() =>
  stage.value === "submit" ? submitTotal.value : count.value,
);
function restore() {
  minimized.value = false;
  dialog.value?.showModal();
}
function minimize() {
  minimized.value = true;
  dialog.value?.close();
}
const dialog = ref<HTMLDialogElement>();
const cache = useQueryClient();
const toast = useToast();
const sessionEnabled = useSessionEnabled();
const rows = ref<Row[]>([]);
const count = ref(0);
const stage = ref<"preview" | "submit" | "">("");
const progress = ref("");
const preparing = ref("");
const attempted = ref(false);
const pending = computed(() =>
  rows.value.filter((row) => row.plan && !row.blocked && !row.jobId),
);
const submitted = computed(() => rows.value.filter((row) => row.jobId).length);
const modes = computed(() => [
  ...new Set(pending.value.map((row) => row.plan!.mode)),
]);
const action = computed(() =>
  modes.value.length === 1
    ? (organizeActions[modes.value[0]] ?? "开始整理")
    : "开始整理",
);
let generation = 0;
let previewController: AbortController | undefined;

onBeforeUnmount(() => {
  previewController?.abort();
  generation++;
});

async function prepare(
  row: Row,
  configRevision: () => Promise<number>,
  signal: AbortSignal,
) {
  const item = row.media;
  if ("phase" in item && mediaStage(item) === "in_library") {
    row.blocked = "已入库";
    return;
  }
  if ("activity" in item && item.activity?.startsWith("scrap")) {
    row.blocked = mediaActivity(item);
    return;
  }
  if ("phase" in item && item.phase !== "review") {
    row.blocked = phaseReason(item.phase);
    return;
  }
  const detail = await request<Detail>(`/media/${item.id}`, { signal });
  const existing = detail.plans.find((plan) =>
    ["confirmed", "executing", "needs_attention"].includes(plan.status),
  );
  if (existing) {
    row.existingId = existing.id;
    row.blocked = "已有未完成的整理记录。打开详情可查看进度或重新预览。";
    return;
  }
  if (detail.media.revision !== item.revision) {
    row.blocked = "信息已变化，请重新审阅。";
    return;
  }
  // Opening a cancelled preview again should not hash large files or accumulate drafts.
  const latest = detail.plans[0];
  let plan: Plan | undefined;
  if (latest?.status === "draft") {
    const draft = await request<Plan>(`/plans/${latest.id}`, { signal });
    if (
      draft.status === "draft" &&
      !draft.conflicts.length &&
      draft.media_revision === item.revision &&
      draft.config_revision === (await configRevision())
    ) {
      plan = draft;
    }
  }
  plan ??= await request<Plan>(`/media/${item.id}/plans`, {
    method: "POST",
    signal,
  });
  row.plan = plan;
  if (plan.media_revision !== item.revision || plan.media_id !== item.id) {
    row.blocked = "信息已变化，请重新审阅。";
  } else if (plan.conflicts.length) {
    row.blocked = plan.conflicts.join("；");
  } else if (!plan.operations.length) {
    row.blocked = "没有可执行的文件操作。";
  }
}

// Match the engine's case-insensitive reservations before any job is queued.
function checkTargets() {
  const owners = new Map<string, Row>();
  for (const row of pending.value) {
    for (const { target } of row.plan!.operations) {
      const key = target.toLowerCase();
      const other = owners.get(key);
      if (other && other !== row) {
        row.blocked = other.blocked = `本批次目标重名，需单独核对：${target}`;
      } else {
        owners.set(key, row);
      }
    }
  }
}

async function open(
  items: (Media | MediaItem)[],
  submittedCallback?: (id: string) => void,
) {
  if (!items.length || dialog.value?.open) return;
  if (minimized.value) {
    restore();
    toast.info("已打开上一批整理，请先处理或关闭它。");
    return;
  }
  onSubmitted = submittedCallback;
  const current = ++generation;
  const controller = new AbortController();
  previewController = controller;
  let revision: Promise<number> | undefined;
  const configRevision = () =>
    (revision ??= request<{ revision: number }>("/settings", {
      signal: AbortSignal.any([controller.signal, AbortSignal.timeout(30_000)]),
    }).then((data) => data.revision));
  attempted.value = false;

  count.value = items.length;
  rows.value = [];
  stage.value = "preview";
  dialog.value?.showModal();
  for (const media of items) {
    if (!sessionEnabled.value || current !== generation) return;
    preparing.value = media.identifier || "当前条目";
    const row: Row = { media, key: newIntentKey() };
    try {
      const signal = AbortSignal.any([
        controller.signal,
        AbortSignal.timeout(30_000),
      ]);
      await prepare(row, configRevision, signal);
    } catch (cause) {
      row.blocked =
        cause instanceof DOMException && cause.name === "TimeoutError"
          ? "预览等待超时，请检查源目录和输出目录后重试。"
          : cause instanceof Error
            ? cause.message
            : String(cause);
    }
    if (current !== generation) return;
    rows.value.push(row);
  }
  checkTargets();
  stage.value = "";
  void cache.invalidateQueries({ queryKey: ["detail"] });
  void cache.invalidateQueries({ queryKey: ["media"] });
}
defineExpose({ open });

function close() {
  if (stage.value === "submit") {
    minimize();
    return;
  }
  previewController?.abort();
  generation++;
  stage.value = "";
  dialog.value?.close();
  if (submitted.value)
    toast.info(`已提交 ${submitted.value} 项整理任务，可在任务中心查看进度。`);
  rows.value = [];
  onSubmitted = undefined;
}

async function approve() {
  if (stage.value || !pending.value.length) return;
  const current = generation;
  const batch = pending.value;
  submitDone.value = 0;
  submitTotal.value = batch.length;
  stage.value = "submit";
  attempted.value = true;
  try {
    for (const [index, row] of batch.entries()) {
      if (!sessionEnabled.value || current !== generation) return;
      progress.value = `正在提交 ${index + 1} / ${batch.length}`;
      row.error = "";
      try {
        const job = await submitPlan(row.plan!, row.key, (confirmed) => {
          row.plan = confirmed;
          cache.setQueryData(["plan", confirmed.id], confirmed);
        });
        row.jobId = job.job_id;
        onSubmitted?.(row.media.id);
      } catch (cause) {
        const message = cause instanceof Error ? cause.message : String(cause);
        if (row.plan!.status === "confirmed") {
          row.error = `整理任务提交结果待核对：${message}`;
        } else {
          row.blocked =
            cause instanceof ApiError
              ? message
              : "暂时无法确认是否已提交整理，请查看详情。";
        }
      }
      submitDone.value++;
    }
  } finally {
    stage.value = "";
    void cache.invalidateQueries();
    if (minimized.value && current === generation) {
      if (submitted.value)
        toast.info(
          `已提交 ${submitted.value} 项整理任务，可在任务中心查看进度。`,
        );
      const failed = batch.filter((row) => !row.jobId).length;
      minimized.value = failed > 0;
      if (!failed) {
        rows.value = [];
        onSubmitted = undefined;
      }
      if (failed)
        toast.warning(
          `${failed} 项整理任务提交未确认，请核对已有计划与任务中心。`,
        );
    }
  }
  if (
    current === generation &&
    dialog.value?.open &&
    rows.value.length === 1 &&
    rows.value[0].jobId
  ) {
    const id = rows.value[0].jobId;
    close();
    await navigate(`/jobs/${id}`);
  }
}
</script>

<template>
  <button v-if="minimized" class="background-preview" @click="restore">
    {{
      stage === "preview"
        ? "查看整理预览进度"
        : stage === "submit"
          ? "查看提交进度"
          : attempted
            ? "查看提交结果"
            : "查看整理预览"
    }}
    <template v-if="stage"
      >{{ done }} / {{ total }}
      <progress :value="done" :max="total" aria-label="后台整理进度"
    /></template>
  </button>
  <dialog
    ref="dialog"
    class="confirm-dialog approval"
    aria-labelledby="approval-title"
    aria-describedby="approval-status"
    @cancel.prevent="stage ? minimize() : close()"
  >
    <header>
      <h2 id="approval-title">
        {{ count > 1 ? "预览批量整理" : "预览文件整理" }}
      </h2>
      <div id="approval-status" class="muted" role="status">
        <template v-if="stage === 'preview'">
          已检查 {{ rows.length }} / {{ count }} 项 · 正在核对 {{ preparing }}
        </template>
        <template v-else-if="stage === 'submit'">{{ progress }}</template>
        <template v-else>
          {{
            attempted
              ? `已提交整理任务 ${submitted} / ${rows.length} 项`
              : `${pending.length} / ${rows.length} 项可以整理`
          }}
          <span v-if="rows.length > pending.length + submitted">
            · 跳过 {{ rows.length - pending.length - submitted }} 项</span
          >
        </template>
      </div>
      <progress
        v-if="stage"
        :value="done"
        :max="total"
        :aria-label="stage === 'preview' ? '整理预览进度' : '提交进度'"
      />
    </header>
    <div v-if="rows.length && !minimized" class="approval-list">
      <article v-for="row in rows" :key="row.media.id">
        <div class="row-heading">
          <strong class="mono">{{
            row.media.identifier || "待确认标识"
          }}</strong>
          <button
            v-if="row.jobId"
            class="text-action"
            :disabled="!!stage"
            @click="
              close();
              navigate('/jobs/' + row.jobId);
            "
          >
            查看任务进度
          </button>
          <button
            v-else-if="row.plan || row.existingId"
            class="text-action"
            :disabled="!!stage"
            @click="
              close();
              navigate('/plans/' + (row.existingId || row.plan?.id));
            "
          >
            查看整理详情
          </button>
          <button
            v-else
            class="text-action"
            :disabled="!!stage"
            @click="
              close();
              navigate('/media/' + row.media.id + '/review');
            "
          >
            审阅
          </button>
        </div>
        <div class="muted small title" :title="mediaTitle(row.media)">
          {{ mediaTitle(row.media) }}
        </div>
        <div v-if="row.blocked || row.error" class="text-danger">
          {{ row.blocked || row.error }}
        </div>
        <template v-if="row.plan && !row.blocked && !row.jobId">
          <div class="approval-target">
            <span class="muted small">
              {{
                modes.length > 1
                  ? (organizeActions[row.plan.mode] || "整理文件") + " · "
                  : ""
              }}{{
                row.plan.mode === "metadata_only" ? "写入位置" : "目标位置"
              }}
              <template v-if="row.plan.destination?.library_name">
                · {{ row.plan.destination.library_name }}</template
              >
            </span>
            <div class="path">
              {{
                displayPath(row.plan.destination?.directory || row.plan.operations[0]?.target)
              }}
            </div>
          </div>
          <div
            v-for="warning in row.plan.warnings"
            :key="warning"
            class="text-warning"
          >
            {{ warning }}
          </div>
          <details :open="rows.length === 1 && !stage">
            <summary>
              源文件与目标文件 · {{ row.plan.operations.length }} 项
            </summary>
            <div
              v-for="op in row.plan.operations"
              :key="op.target"
              class="operation small"
            >
              <strong
                >{{ operationLabels[op.kind] || op.kind
                }}{{ op.optional ? "（可选）" : "" }}</strong
              >
              <span v-if="row.plan.native_move_targets?.includes(op.target)" class="muted"> · 同卷移动</span>
              <div v-if="op.source" class="path muted">{{ displayPath(op.source) }} →</div>
              <div class="path">{{ displayPath(op.target) }}</div>
            </div>
          </details>
        </template>
      </article>
    </div>
    <footer>
      <div
        v-if="!stage && pending.length"
        class="impact"
        :class="{ 'text-danger': modes.includes('move') }"
      >
        <strong v-for="mode in modes" :key="mode">{{
          modeLabels[mode] || mode
        }}</strong>
        <div class="small muted">
          {{
            attempted
              ? "重试只处理提交结果待核对的条目。"
              : "任务将在后台执行，可在任务中心查看进度。"
          }}
        </div>
        <button
          v-if="!attempted"
          class="text-action"
          @click="
            close();
            navigate('/settings/output');
          "
        >
          更改整理方式
        </button>
      </div>
      <div class="dialog-actions">
        <button v-if="stage === 'preview'" class="primary" @click="minimize">
          后台继续预览
        </button>
        <button autofocus @click="close">
          {{
            stage === "submit"
              ? "关闭窗口，继续提交"
              : attempted || (!pending.length && !stage)
                ? "关闭"
                : "取消"
          }}
        </button>
        <button
          v-if="submitted && !stage"
          @click="
            close();
            navigate('/jobs?kind=organize');
          "
        >
          查看整理任务
        </button>
        <button
          v-if="stage === 'submit' || (!stage && pending.length)"
          class="primary"
          :disabled="!!stage"
          @click="approve"
        >
          {{
            stage
              ? "正在提交…"
              : attempted
                ? `重试提交 ${pending.length} 项`
                : pending.length === 1
                  ? action
                  : `${action}（${pending.length} 项）`
          }}
        </button>
      </div>
    </footer>
  </dialog>
</template>

<style scoped>
.background-preview {
  margin-bottom: var(--space-4);
  max-width: 100%;
  flex-wrap: wrap;
}
progress {
  width: 100%;
  height: 0.65rem;
  accent-color: var(--primary);
}
dialog.approval[open] {
  display: flex;
  flex-direction: column;
  width: 48rem;
  max-height: calc(var(--workspace-viewport-h) - 3rem);
  padding: 0;
  overflow-wrap: anywhere;
}
header,
footer,
article {
  padding: var(--space-4) var(--space-6);
}
header {
  border-bottom: 1px solid var(--border);
}
.approval-list {
  overflow: auto;
  overscroll-behavior: contain;
}
article + article,
footer {
  border-top: 1px solid var(--border);
}
.row-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
}
.row-heading button {
  flex-shrink: 0;
}
.title {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.approval-target {
  margin-block: var(--space-2);
}
.path {
  white-space: normal;
  overflow-wrap: anywhere;
}
summary {
  color: var(--foreground-link);
  padding-block: var(--space-2);
}
.operation {
  padding: var(--space-3);
  background: var(--subtle);
}
.operation + .operation {
  border-top: 1px solid var(--hairline);
}
.impact {
  margin-bottom: var(--space-4);
}
.impact strong {
  display: block;
}
@media (max-width: 759px) {
  header,
  footer,
  article {
    padding: var(--space-3) var(--space-4);
  }
}
</style>
