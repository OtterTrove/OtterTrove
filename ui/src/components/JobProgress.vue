<script setup lang="ts">
import { computed, inject } from "vue";
import { label, text, type Job, type Metadata } from "../api";
import { bytes, displayPath } from "../domain";
import { progressKey } from "../progress";

const props = defineProps<{
  job: Pick<Job, "id" | "kind" | "status">;
  fallback?: Metadata;
  compact?: boolean;
}>();
const active = inject(progressKey);
const data = computed<Metadata>(() =>
  props.job.status === "queued"
    ? {}
    : (active?.value[props.job.id] ?? props.fallback ?? {}),
);
const phases: Record<string, string> = {
  verify: "校验源文件",
  prepare: "准备目标文件",
  copy: "复制文件",
  link: "创建硬链接",
  native_move: "同卷移动",
  verify_target: "校验目标文件",
  publish: "校验并写入目标位置",
  move: "核对目标并移除源文件",
  reset_verify: "核对源文件和暂存文件",
  reset_cleanup: "清理暂存文件",
  reset_preview: "生成新的整理预览",
  finalize: "更新媒体库",
  complete: "正在收尾",
  index_walk: "读取媒体库目录",
  index_write: "写入媒体库索引",
  scan_walk: "遍历工作目录",
  scan_groups: "识别文件分组",
  scan_check: "核对已有文件",
};
const phase = computed(() => text(data.value.phase));
const heading = computed(() =>
  props.job.status === "queued"
    ? "等待执行"
    : (phases[phase.value] ?? label(props.job.kind)),
);
const fileTask = computed(() =>
  ["reset_organize", "organize"].includes(props.job.kind),
);
const unit = computed(
  () =>
    (
      ({
        index_walk: "个目录",
        index_write: "个目录",
        scan_walk: "个目录项",
        scan_groups: "组",
        scan_check: "个文件",
        scrape: "项",
        rescrape_library: "部影片",
        apply_nfo_mappings: "部影片",
        preview_nfo_mappings: "部影片",
      }) as Record<string, string>
    )[phase.value] ?? (fileTask.value ? "个文件" : "项"),
);
const total = computed(() => Number(data.value.total) || 0);
const completed = computed(() => Number(data.value.completed) || 0);
const size = computed(() =>
  typeof data.value.bytes === "number" && phase.value !== "link"
    ? Number(data.value.size) || 0
    : 0,
);
const transferred = computed(() => Number(data.value.bytes) || 0);
const speed = computed(() => {
  const rate = data.value.rate;
  if (typeof rate !== "number" || rate < 0 || phase.value === "link") return "";
  return typeof data.value.bytes === "number"
    ? bytes(Math.round(rate)) + "/秒"
    : Number(rate.toFixed(1)) + " " + unit.value + "/秒";
});
const sources = computed(() => Number(data.value.sources_total) || 0);
const sourceCount = computed(() => Number(data.value.sources_done) || 0);
</script>
<template>
  <section
    v-if="job.status === 'running' || job.status === 'queued'"
    class="task-progress"
    :class="{ compact }"
    :aria-label="fileTask ? '文件整理进度' : '任务进度'"
  >
    <div class="line">
      <h3 v-if="!compact">{{ heading }}</h3>
      <span
        v-else-if="heading !== label(job.kind) && job.status !== 'queued'"
        >{{ heading }}</span
      >
      <span v-if="total">{{ completed }} / {{ total }} {{ unit }}</span>
      <span v-else-if="data.completed != null"
        >已检查 {{ completed }} {{ unit }}</span
      >
      <span v-if="speed">{{ speed }}</span>
    </div>
    <progress
      v-if="total && !(compact && size)"
      :aria-label="fileTask ? '当前阶段的文件进度' : '当前阶段进度'"
      :value="completed"
      :max="total"
    />
    <progress v-else-if="!size && sources <= 1" :aria-label="heading" />
    <div v-if="data.candidates != null && !compact">
      {{ data.candidates }} 个候选文件
    </div>
    <div v-if="sources" class="line">
      <span v-if="data.source">正在请求 {{ data.source }}</span>
      <span v-else>正在处理刮削结果</span>
      <span v-if="sources > 1">{{ sourceCount }} / {{ sources }} 个来源</span>
    </div>
    <progress
      v-if="sources > 1"
      aria-label="当前条目的来源进度"
      :max="sources"
      :value="sourceCount"
    />
    <div v-if="data.file && !compact" class="path">{{ displayPath(text(data.file)) }}</div>
    <template v-if="size">
      <progress
        aria-label="当前文件的读取或复制进度"
        :max="size"
        :value="transferred"
      />
      <div class="line">
        <span>{{ bytes(transferred) }} / {{ bytes(size) }}</span
        ><span
          >{{ Math.min(100, Math.floor((transferred * 100) / size)) }}%</span
        >
      </div>
    </template>
  </section>
</template>
<style scoped>
.task-progress {
  display: grid;
  gap: var(--space-3);
  margin-block: var(--space-5);
  padding: var(--panel-padding);
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
  min-width: 0;
  white-space: normal;
}
.line {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: var(--space-2);
  align-items: center;
}
progress {
  width: 100%;
  min-width: 0;
  height: 0.85rem;
  accent-color: var(--primary);
}
.compact {
  margin: var(--space-2) 0 0;
  padding: 0;
  background: none;
  border: 0;
  font-size: var(--text-xs);
  gap: var(--space-1);
  max-width: 24rem;
}
.compact progress {
  height: 0.55rem;
}
</style>
