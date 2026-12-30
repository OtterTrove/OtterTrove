<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { request, type Job, type NfoRule } from "../api";
import { navigate } from "../navigation";
import { useToast } from "../toast";
import { newIntentKey } from "../intent";
import AppSelect from "../components/AppSelect.vue";
import SearchField from "../components/SearchField.vue";
type Summary = {
  movies: number;
  files: number;
  changed: number;
  affected: number;
  affected_libraries: number;
  errors: number;
  missing: number;
  replace: number;
  remove: number;
  merge: number;
  updated: number;
  unchanged: number;
  libraries: Record<string, string>;
};
type Row = {
  movie_id: string;
  title: string;
  library: string;
  file: string;
  done: boolean;
  error?: string;
  diff?: {
    field: string;
    action: string;
    before: string;
    after: string | null;
  };
};
type Report = {
  status: string;
  processed: number;
  movies: number;
  rules: NfoRule[];
  summary: Summary | null;
  items: Row[];
  total: number;
  apply_id?: string;
};
const props = defineProps<{ job: Job }>();
const preview = computed(() => props.job.kind === "preview_nfo_mappings");
const filters = ref({ library_id: "", rule: "", action: "", q: "" }),
  offset = ref(0);
watch(filters, () => (offset.value = 0), { deep: true });
const params = computed(() =>
  new URLSearchParams({
    ...filters.value,
    offset: String(offset.value),
  }).toString(),
);
const path = "/nfo-mappings/previews/" + props.job.id;
const cache = useQueryClient(),
  toast = useToast();
const report = useQuery({
  queryKey: computed(() => [
    "mapping-report",
    props.job.id,
    props.job.attempt,
    props.job.status,
    params.value,
  ]),
  queryFn: ({ signal }) =>
    request<Report>(path + "?" + params.value, { signal }),
  refetchInterval: (q) =>
    ["queued", "running"].includes(q.state.data?.status ?? "") ? 1500 : false,
  placeholderData: (previous) => previous,
});
const data = report.data;
const summary = computed(() => data.value?.summary);
const actions = [
  { value: "", label: "全部变更" },
  { value: "replace", label: "替换" },
  { value: "remove", label: "移除" },
  { value: "merge", label: "合并重复项" },
  { value: "error", label: "异常和跳过" },
];
const dialog = ref<HTMLDialogElement>(),
  busy = ref(false),
  error = ref("");
const intent = newIntentKey();
async function apply() {
  busy.value = true;
  error.value = "";
  try {
    const job = await request<{ job_id: string }>(path + "/apply", {
      method: "POST",
      headers: { "Idempotency-Key": intent },
    });
    const foreground = dialog.value?.open;
    dialog.value?.close();
    toast.info("已提交 NFO 更新任务。");
    void cache.invalidateQueries({ queryKey: ["jobs"] });
    if (foreground)
      await navigate("/jobs/" + job.job_id + "?kind=apply_nfo_mappings");
  } catch (e) {
    error.value = (e as Error).message;
    if (!dialog.value?.open) toast.failed("提交任务", e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section class="section-block report">
    <p v-if="report.error.value" class="feedback error" role="alert">
      {{ report.error.value.message }}
      <button @click="report.refetch()">重试</button>
    </p>
    <p v-else-if="!data">正在读取任务…</p>
    <template
      v-else-if="!summary && !['queued', 'running'].includes(job.status)"
    >
      <p>已检查 {{ data.processed }} / {{ data.movies }} 部影片</p>
      <progress
        :max="data.movies"
        :value="data.processed"
        aria-label="处理进度"
      />
    </template>
    <template v-else-if="summary">
      <div class="section-heading">
        <h2>{{ preview ? "修改预览" : "更新结果" }}</h2>
        <button
          v-if="data.apply_id"
          @click="navigate('/jobs/' + data.apply_id)"
        >
          查看更新任务
        </button>
        <button
          v-else-if="preview"
          class="primary"
          :disabled="busy || !summary.changed || data.status !== 'succeeded'"
          @click="dialog?.showModal()"
        >
          确认更新 {{ summary.changed }} 个 NFO
        </button>
      </div>
      <p>
        {{ Object.values(summary.libraries).join("、") }} ·
        {{ data.processed }} 部影片 · {{ summary.files }} 个 NFO
      </p>
      <div class="stats">
        <div>
          <strong>{{ preview ? summary.changed : summary.updated }}</strong
          >{{ preview ? "待修改" : "已更新" }}
        </div>
        <div>
          <strong>{{ summary.unchanged }}</strong
          >无需修改
        </div>
        <div>
          <strong>{{ summary.missing }}</strong
          >缺少 NFO
        </div>
        <div>
          <strong>{{ summary.errors }}</strong
          >异常
        </div>
      </div>
      <p class="muted">
        {{ preview ? "预计" : "计划" }}替换 {{ summary.replace }} 项，移除
        {{ summary.remove }} 项，合并 {{ summary.merge }} 项。
      </p>
      <div class="filters">
        <SearchField
          v-model="filters.q"
          label="搜索影片或文件"
          placeholder="搜索影片或文件"
        />
        <AppSelect
          v-model="filters.library_id"
          label="媒体库"
          :options="[
            { value: '', label: '全部媒体库' },
            ...Object.entries(summary.libraries).map(([value, label]) => ({
              value,
              label,
            })),
          ]"
        />
        <AppSelect
          v-model="filters.rule"
          label="映射规则"
          :options="[
            { value: '', label: '全部规则' },
            ...data.rules
              .filter((r) => r.enabled)
              .map((r) => ({
                value: r.id,
                label:
                  r.source +
                  ' → ' +
                  (r.action === 'remove' ? '移除' : r.target) +
                  ' · ' +
                  { both: '通用', genre: '类别', tag: '标签' }[r.scope],
              })),
          ]"
        />
        <AppSelect
          v-model="filters.action"
          label="变更类型"
          :options="actions"
        />
      </div>
      <p class="muted small" v-if="preview && summary.changed">
        筛选仅用于查看差异，确认时将更新预览中的全部变更。
      </p>
      <div class="changes" :aria-busy="report.isFetching.value">
        <div class="head muted small">
          <span>影片与文件</span><span>字段</span><span>原始值</span
          ><span>更新后</span>
        </div>
        <div v-for="(r, i) in data.items" :key="i" class="diff">
          <div>
            <a
              v-if="r.title && r.title !== r.movie_id && r.title !== '影片不可用'"
              :href="'#/library/' + r.movie_id"
              @click.prevent="navigate('/library/' + r.movie_id)"
              >{{ r.title }}</a
            ><span v-else>影片不可用</span>
            <small>{{ [r.library, r.file || "无文件"].filter(Boolean).join(" · ") }}</small>
          </div>
          <template v-if="r.diff">
            <span>{{ r.diff.field === "tag" ? "标签" : "类别" }}</span>
            <span class="old">{{ r.diff.before }}</span>
            <span :class="r.diff.action === 'remove' ? 'text-danger' : 'new'"
              >{{
                r.diff.after ??
                (r.diff.action === "merge" ? "合并重复项" : "移除")
              }}<small v-if="!preview">{{
                r.done ? "已更新" : "未写入"
              }}</small></span
            >
          </template>
          <span v-if="r.error" class="text-danger reason">{{ r.error }}</span>
        </div>
        <p v-if="!data.items.length" class="empty-note">
          {{
            summary.changed || summary.errors
              ? "没有符合筛选条件的记录"
              : "没有需要修改的字段"
          }}
        </p>
      </div>
      <div class="dialog-actions" v-if="offset || data.total > 50">
        <button :disabled="!offset" @click="offset -= 50">上一页</button
        ><span>{{ offset / 50 + 1 }} / {{ Math.ceil(data.total / 50) }}</span
        ><button :disabled="offset + 50 >= data.total" @click="offset += 50">
          下一页
        </button>
      </div>
      <dialog ref="dialog" class="confirm-dialog" aria-labelledby="nfo-confirm">
        <h2 id="nfo-confirm">更新 {{ summary.changed }} 个 NFO</h2>
        <p>
          将更新
          {{
            summary.affected_libraries ?? Object.keys(summary.libraries).length
          }}
          个媒体库中 {{ summary.affected }}
          部影片的类别和标签，包含分盘副本。视频、海报和其他字段保持不变。
        </p>
        <p>
          <strong class="text-danger"
            >不会创建备份，已写入的修改无法撤销。取消任务只会停止后续写入。</strong
          >
        </p>
        <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
        <progress v-if="busy" aria-label="正在提交任务" />
        <div class="dialog-actions">
          <button @click="dialog?.close()">
            {{ busy ? "后台继续提交" : "返回预览" }}</button
          ><button class="primary" :disabled="busy" @click="apply">
            {{ busy ? "提交中…" : "确认更新 " + summary.changed + " 个 NFO" }}
          </button>
        </div>
      </dialog>
    </template>
  </section>
</template>
<style scoped>
.report {
  display: grid;
  gap: 16px;
  min-width: 0;
  overflow-wrap: anywhere;
  container-type: inline-size;
}
.report progress {
  width: 100%;
  accent-color: var(--primary);
}
.stats,
.filters {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}
.stats {
  background: var(--subtle);
  border-radius: var(--radius-md);
  padding: 16px;
  color: var(--muted);
}
.stats strong {
  display: block;
  font-size: var(--text-xl);
  color: var(--text);
}
.stats > div:first-child strong {
  color: var(--primary);
}
.filters > * {
  min-width: 0;
  width: 100%;
}
.diff,
.head {
  display: grid;
  grid-template-columns: minmax(0, 2fr) 60px 1fr 1fr;
  gap: 12px;
  align-items: center;
  padding: 12px 0;
  border-bottom: 1px solid var(--border);
}
.diff small {
  display: block;
  color: var(--muted);
}
.diff .reason {
  grid-column: 1/-1;
}
.new {
  color: var(--success);
}
.dialog-actions {
  align-items: center;
}
@container (max-width:680px) {
  .stats,
  .filters {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .head {
    display: none;
  }
  .diff {
    grid-template-columns: 42px 1fr 1fr;
    gap: 8px;
  }
  .diff > div {
    grid-column: 1/-1;
  }
  .old:after {
    content: " →";
    color: var(--muted);
  }
}
</style>
