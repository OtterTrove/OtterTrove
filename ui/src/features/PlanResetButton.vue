<script setup lang="ts">
import { computed, ref, useId } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { request, submit, type Job, type Page, type Plan } from "../api";
import { newIntentKey } from "../intent";
import { navigate } from "../navigation";
import type { PlanJournal } from "../planApproval";
import { useSessionEnabled } from "../session";
import { useToast } from "../toast";

const props = defineProps<{ plan: Plan; disabled?: boolean }>();
const emit = defineEmits<{ busy: [value: boolean] }>();
const dialog = ref<HTMLDialogElement>();
const busy = ref(false);
const error = ref("");
const titleId = useId();
const helpId = useId();
const session = useSessionEnabled();
const cache = useQueryClient();
const toast = useToast();
const keys = new Map<string, string>();
const enabled = computed(
  () =>
    session.value &&
    ["confirmed", "needs_attention"].includes(props.plan.status),
);
const jobs = useQuery({
  enabled,
  queryKey: computed(() => ["plan-jobs", props.plan.id]),
  queryFn: () =>
    request<Page<Job>>(
      `/jobs?plan_id=${encodeURIComponent(props.plan.id)}&limit=50`,
    ),
  refetchInterval: 5000,
});
const journal = useQuery({
  enabled,
  queryKey: computed(() => ["plan-journal", props.plan.id]),
  queryFn: () => request<PlanJournal>(`/plans/${props.plan.id}/journal`),
  refetchInterval: 5000,
});
const blocked = computed(() => {
  if (jobs.error.value || journal.error.value)
    return "整理记录暂不可用，请重新读取。";
  if (!jobs.data.value || !journal.data.value) return "正在读取整理记录。";
  const active = jobs.data.value.items.find((job) =>
    ["queued", "running"].includes(job.status),
  );
  if (active) {
    return active.kind === "reset_organize"
      ? "重置正在后台处理。"
      : "任务还在排队或运行，请先取消并等待任务停止。";
  }
  if (
    journal.data.value.operations.some((op) =>
      ["publishing", "published", "deleting", "done"].includes(op.status),
    )
  ) {
    return "文件已开始写入目标位置，请继续原任务核对文件。";
  }
  return "";
});

async function reset(preview: boolean) {
  if (blocked.value || props.disabled || busy.value || !enabled.value) return;
  const previous = props.plan;
  busy.value = true;
  emit("busy", true);
  error.value = "";
  try {
    const intent = `${previous.id}:${preview}`;
    const key = keys.get(intent) ?? newIntentKey();
    keys.set(intent, key);
    const accepted = await submit(
      { kind: "reset_organize", plan_id: previous.id, preview },
      key,
    );
    const foreground = dialog.value?.open;
    dialog.value?.close();
    toast.info("重置任务已加入队列，可在任务中心查看。");
    void cache.invalidateQueries();
    if (foreground) await navigate(`/jobs/${accepted.job_id}`);
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
    if (!dialog.value?.open) toast.failed("提交重置", cause);
    void jobs.refetch();
    void journal.refetch();
  } finally {
    busy.value = false;
    emit("busy", false);
  }
}
</script>

<template>
  <div v-if="enabled" class="plan-reset">
    <button
      :disabled="!!blocked || !!disabled || busy"
      :aria-describedby="blocked ? helpId : undefined"
      @click="
        error = '';
        dialog?.showModal();
      "
    >
      重置整理
    </button>
    <small v-if="blocked" :id="helpId" class="muted">
      {{ blocked }}
      <button
        v-if="jobs.error.value || journal.error.value"
        class="text-action"
        @click="
          jobs.refetch();
          journal.refetch();
        "
      >
        重新读取
      </button>
    </small>
  </div>
  <dialog ref="dialog" class="confirm-dialog" :aria-labelledby="titleId">
    <h2 :id="titleId">重置这次整理</h2>
    <p>
      结束这次任务，核对并清理本任务的暂存文件。源文件和已刮削、审阅的资料会保留。
    </p>
    <p class="muted">核对会在后台执行，可在任务中心查看进度。</p>
    <p v-if="busy" class="muted" role="status">正在加入任务队列…</p>
    <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
    <progress v-if="busy" aria-label="正在提交任务" />
    <div class="dialog-actions">
      <button autofocus @click="dialog?.close()">
        {{ busy ? "后台继续提交" : "返回" }}
      </button>
      <button :disabled="busy || !!blocked || !enabled" @click="reset(true)">
        重置并预览
      </button>
      <button
        class="primary"
        :disabled="busy || !!blocked || !enabled"
        @click="reset(false)"
      >
        开始重置
      </button>
    </div>
  </dialog>
</template>

<style scoped>
.plan-reset {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2) var(--space-3);
}
</style>
