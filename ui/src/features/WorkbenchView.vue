<script setup lang="ts">
import JobProgress from "../components/JobProgress.vue";
import AppSelect from "../components/AppSelect.vue";
import { useSessionEnabled } from "../session";
const sessionEnabled = useSessionEnabled();
import { computed } from "vue";
import { useQuery } from "@tanstack/vue-query";
import {
  request,
  label,
  type Summary,
  type MediaItem,
  type WorkDirectory,
  type Job,
  type Page,
} from "../api";
import { locationState, navigate } from "../navigation";
import { mediaActivity, mediaFollowup, mediaNote, mediaStages, mediaTitle, formatDate, jobObject } from "../domain";
import AppIcon from "../components/AppIcon.vue";
import StatusBadge from "../components/StatusBadge.vue";
import { usePreview } from "../planApproval";
defineProps<{ desktop: boolean }>();

const library = computed(() => locationState.value.params.get("library") || "");
const libraries = useQuery({
  enabled: sessionEnabled,
  queryKey: ["work-directories"],
  queryFn: () => request<WorkDirectory[]>("/work-directories"),
});
const summary = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => ["workbench", library.value]),
  queryFn: () =>
    request<Summary>(
      `/workbench?library_id=${encodeURIComponent(library.value)}`,
    ),
});
const recent = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => ["recent-jobs", library.value]),
  queryFn: () =>
    request<Page<Job>>(
      `/jobs?limit=5&library_id=${encodeURIComponent(library.value)}`,
    ),
  refetchInterval: 10000,
});
const stageCounts = computed(() => summary.data.value?.stage_counts ?? {});
const inLibrary = computed(() => stageCounts.value.in_library ?? 0);
const attentionCount = computed(() =>
  Object.entries(summary.data.value?.media_counts || {})
    .filter(([phase]) =>
      ["needs_attention", "unidentified", "needs_review", "review"].includes(
        phase,
      ),
    )
    .reduce((total, [, value]) => total + value, 0),
);
function browse(stage = "") {
  const params = new URLSearchParams();
  if (library.value) params.set("library", library.value);
  if (stage) params.set("stage", stage);
  void navigate("/media?" + params);
}
const nextStage = computed(() =>
  mediaStages.find(
    (s) => s.id !== "in_library" && (stageCounts.value[s.id] || 0) > 0,
  ),
);
function jobLink(id = "", status = "") {
  const params = new URLSearchParams();
  if (library.value) params.set("library", library.value);
  if (status) params.set("status", status);
  return (
    "/jobs" +
    (id ? "/" + encodeURIComponent(id) : "") +
    (params.size ? "?" + params : "")
  );
}
const activeCount = computed(
  () =>
    (summary.data.value?.job_counts.running || 0) +
    (summary.data.value?.job_counts.queued || 0),
);
const active = computed(() =>
  recent.data.value?.items.find((job) =>
    ["running", "queued"].includes(job.status),
  ),
);
const openPreview = usePreview();
function pendingAction(item: MediaItem) {
  return mediaFollowup(item)?.label ||
    (item.phase === "needs_review" ? "检查文件分组" :
      item.phase === "unidentified" ? "确认标识" : "整理文件…");
}
function openPending(item: MediaItem) {
  const followup = mediaFollowup(item);
  if (followup) void navigate(followup.path);
  else if (item.phase === "review") openPreview([item]);
  else void navigate(`/media/${item.id}/review?section=${item.phase === "needs_review" ? "grouping" : "review"}`);
}
</script>
<template>
  <section>
    <div class="page-heading">
      <div>
        <h1>整理工作台</h1>
      </div>
      <div v-if="libraries.data.value?.length" class="heading-actions">
        <AppSelect
          :model-value="library"
          @update:model-value="
            navigate(`/workbench?library=${encodeURIComponent(String($event))}`)
          "
          label="工作台工作目录范围"
          :options="[
            { value: '', label: '全部工作目录' },
            ...(libraries.data.value || []).map((i) => ({
              value: i.id,
              label: i.name,
            })),
          ]"
        /><button
          class="primary"
          @click="
            navigate(
              libraries.data.value?.length
                ? `/media?library=${library}`
                : '/settings/work-directories',
            )
          "
        >
          <AppIcon :name="libraries.data.value?.length ? 'media' : 'plus'" />{{
            libraries.data.value?.length ? "文件整理" : "添加工作目录"
          }}
        </button>
      </div>
    </div>
    <div v-if="summary.error.value" class="feedback error" role="alert">
      <span>{{ summary.error.value.message }}</span
      ><button @click="summary.refetch()">重试读取</button>
    </div>
    <div
      v-if="summary.isPending.value"
      class="skeleton-list"
      aria-label="正在读取工作台"
    >
      <div v-for="n in 4" :key="n" />
    </div>
    <template v-else-if="summary.data.value">
      <section
        v-if="summary.data.value.total || libraries.data.value?.length"
        class="pipeline"
        aria-label="媒体处理进度"
      >
        <div class="pipeline-heading">
          <div>
            <h2>
              {{ summary.data.value.total.toLocaleString() }}
              <span>个媒体条目</span>
            </h2>
          </div>
        </div>
        <progress
          v-if="summary.data.value.total"
          class="organized-progress"
          aria-label="已入库条目"
          :value="inLibrary"
          :max="summary.data.value.total"
        />
        <div class="pipeline-stages">
          <button
            v-for="s in mediaStages"
            :key="s.id"
            :class="{ recommended: nextStage === s }"
            @click="browse(s.id)"
            :aria-label="
              s.label +
              '，' +
              (stageCounts[s.id] || 0) +
              ' 项，查看媒体'
            "
          >
            <span class="stage-label"
              ><AppIcon :name="s.icon" />{{ s.label }}</span
            ><strong>{{
              (stageCounts[s.id] || 0).toLocaleString()
            }}</strong>
            <AppIcon name="chevron-right" class="stage-arrow" />
          </button>
        </div>
        <div class="pipeline-next">
          <span v-if="nextStage">{{
            nextStage.id === "not_scraped"
              ? "先刮削标题、封面等资料。"
              : "资料已获取，可以审阅或整理文件。"
          }}</span><span v-else>{{
            summary.data.value.total
              ? "当前范围没有待推进的条目。"
              : "扫描工作目录后，这里会显示各阶段的条目。"
          }}</span>
          <button
            v-if="nextStage"
            class="text-action"
            @click="browse(nextStage.id)"
          >
            {{ nextStage.id === "not_scraped" ? "查看未刮削文件" : "查看已刮削文件" }} <AppIcon name="arrow" />
          </button>
        </div>
      </section>
      <div v-if="active" class="activity-strip">
        <AppIcon name="jobs" />
        <div>
          <strong>{{ label(active.kind) }} · {{ label(active.status) }}</strong>
          <p>
            {{ jobObject(active) }}<span v-if="active.cancel_requested"> · 已请求取消</span>
          </p>
        </div>
        <button class="text-action" @click="navigate(jobLink(active.id))">
          查看任务 <AppIcon name="arrow" />
        </button>
      </div>
      <div v-else-if="activeCount" class="activity-strip">
        <AppIcon name="jobs" /><strong
          >{{ activeCount }} 个后台任务正在运行或排队</strong
        >
        <button
          class="text-action"
          @click="
            navigate(
              jobLink(
                '',
                summary.data.value.job_counts.running ? 'running' : 'queued',
              ),
            )
          "
        >
          查看任务 <AppIcon name="arrow" />
        </button>
      </div>
      <div v-if="libraries.error.value" class="feedback error" role="alert">
        <span>工作目录读取失败：{{ libraries.error.value.message }}</span>
        <button @click="libraries.refetch()">重试</button>
      </div>
      <div v-else-if="libraries.isPending.value" class="empty-note">
        正在读取工作目录…
      </div>
      <div v-else-if="!libraries.data.value?.length" class="empty-state">
        <AppIcon name="media" />
        <h2>从一个目录开始</h2>
        <button class="primary" @click="navigate('/settings/work-directories')">
          添加工作目录
        </button>
      </div>
      <div v-else class="workbench-columns">
        <section>
          <div class="section-heading">
            <h2>
              待处理事项 <span class="muted small">{{ attentionCount }}</span>
            </h2>
            <button
              class="text-action"
              @click="navigate(`/media?phase=attention&library=${library}`)"
            >
              查看全部 <AppIcon name="arrow" />
            </button>
          </div>
          <div v-if="!summary.data.value.attention.length" class="empty-state">
            <AppIcon name="check" />
            <h2>当前范围没有待处理事项</h2>
            <button @click="navigate(`/media?library=${library}`)">
              打开文件整理
            </button>
          </div>
          <div v-else class="attention-list">
            <article
              v-for="item in summary.data.value.attention"
              :key="item.id"
              class="attention-row"
            >
              <AppIcon
                :name="
                  ['needs_attention', 'needs_review'].includes(item.phase)
                    ? 'warning'
                    : 'media'
                "
                :class="item.phase === 'needs_attention' ? 'text-warning' : ''"
              />
              <div>
                <h3>{{ mediaTitle(item) }}</h3>
                <p><span v-if="item.identifier" class="mono">{{ item.identifier }}</span>{{ mediaActivity(item) || mediaNote(item) }}</p>
              </div>
              <button @click="openPending(item)">{{ pendingAction(item) }}</button>
            </article>
          </div>
          <p
            v-if="attentionCount > summary.data.value.attention.length"
            class="muted small section-note"
          >
            已显示
            {{ summary.data.value.attention.length }} 项，共 {{ attentionCount }} 项。
          </p>
        </section>
        <aside>
          <div class="section-heading">
            <h2>最近任务</h2>
            <button class="text-action" @click="navigate(jobLink())">
              全部
            </button>
          </div>
          <p v-if="recent.error.value" class="feedback error">
            {{ recent.error.value.message }}
          </p>
          <div v-else-if="recent.isPending.value" class="skeleton-list" aria-label="正在读取最近任务">
            <div v-for="n in 3" :key="n" />
          </div>
          <p v-else-if="!recent.data.value?.items.length" class="empty-note">
            尚无任务记录。
          </p>
          <article
            v-for="job in recent.data.value?.items"
            :key="job.id"
            class="recent-row"
          >
            <StatusBadge :status="job.status" />
            <button
              class="text-action"
              @click="navigate(jobLink(job.id))"
            >
              <span>{{ label(job.kind) }} · {{ jobObject(job) }}</span> <AppIcon name="chevron-right" /></button
            ><small>{{ formatDate(job.updated_at) }}</small>
            <JobProgress compact :job="job" style="grid-column:1/-1" />
          </article>
          <div class="context-note">
            <strong>{{ desktop ? "桌面运行方式" : "浏览器运行方式" }}</strong>
            <p>
              {{
                desktop
                  ? "关闭窗口将停止核心服务。重新打开后，请核对未完成任务。"
                  : "关闭浏览器页签后，已提交任务继续在服务端执行。"
              }}
            </p>
          </div>
        </aside>
      </div></template
    >
  </section>
</template>
