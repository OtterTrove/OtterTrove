<script setup lang="ts">
import { computed, ref, onBeforeUnmount } from "vue";
import { useQueryClient } from "@tanstack/vue-query";
import {
  request,
  submit,
  type Job,
  type MediaItem,
  type Metadata,
} from "../api";
import { newIntentKey } from "../intent";
import { useSessionEnabled } from "../session";
import { useToast } from "../toast";
import { navigate } from "../navigation";
import {
  additions,
  skipReason,
  useMediaBatch,
  type BatchAction,
  type ScrapeScope,
} from "../mediaBatch";

const { selected } = useMediaBatch();
const cache = useQueryClient();
const session = useSessionEnabled();
const toast = useToast();
const dialog = ref<HTMLDialogElement>();
const action = ref<BatchAction>("scrape");
const scope = ref<ScrapeScope>("new");
const field = ref<"output_tags" | "genre_norm">("output_tags");
const input = ref("");
const items = ref<MediaItem[]>([]);
const running = ref(false),
  finished = ref(false),
  hidden = ref(false);
const processed = ref(0),
  success = ref(0);
const failures = ref<string[]>([]);
const previewAfter = ref(false);
const clipboardError = ref(false);
const keys = new Map<string, string>();
const titles: Record<BatchAction, string> = {
  scrape: "批量刮削",
  edit: "添加标签或分类",
  cancel: "取消所选任务",
  reset: "重置整理",
  copy: "复制标识",
};
const commands: Record<BatchAction, string> = {
  scrape: "开始刮削",
  edit: "确认添加",
  cancel: "确认取消任务",
  reset: "开始重置",
  copy: "复制到剪贴板",
};
const scopes: { id: ScrapeScope; label: string }[] = [
  { id: "new", label: "仅未刮削的条目" },
  { id: "again", label: "重新刮削已完成的条目" },
  { id: "all", label: "全部可刮削的条目" },
];
const scrapeCounts = computed(() => {
  const counts = { new: 0, again: 0, all: 0 };
  for (const item of items.value) {
    if (skipReason(item, "scrape", "all")) continue;
    counts.all++;
    if (skipReason(item, "scrape", "new")) counts.again++;
    else counts.new++;
  }
  return counts;
});
const eligible = computed(() =>
  items.value.filter((item) => !skipReason(item, action.value, scope.value)),
);
const skipped = computed(() =>
  items.value.flatMap((item) => {
    const reason = skipReason(item, action.value, scope.value);
    return reason ? [(item.identifier || "未识别条目") + " · " + reason] : [];
  }),
);
const values = computed(() => [
  ...new Set(
    input.value
      .split(/[,，、\n]/)
      .map((s) => s.trim())
      .filter(Boolean),
  ),
]);
const identifiers = computed(() =>
  [...new Set(eligible.value.map((item) => item.identifier.trim()))].join("\n"),
);
const canRun = computed(
  () =>
    eligible.value.length > 0 &&
    (action.value !== "edit" || values.value.length > 0),
);
const result = computed(() => {
  const verb = {
    scrape: "已提交刮削",
    edit:
      field.value === "output_tags"
        ? "标签已更新或已存在"
        : "分类已更新或已存在",
    cancel: "已请求取消",
    reset: "已提交重置",
    copy: "已复制",
  }[action.value];
  return [
    verb + " " + success.value + " 项",
    failures.value.length ? "未完成 " + failures.value.length + " 项" : "",
    skipped.value.length ? "跳过 " + skipped.value.length + " 项" : "",
  ]
    .filter(Boolean)
    .join("，");
});
let disposed = false;
onBeforeUnmount(() => {
  disposed = true;
});
function open(kind: BatchAction) {
  if (running.value || dialog.value?.open) return;
  items.value = [...selected.value.values()];
  action.value = kind;
  scope.value =
    kind === "scrape" && !scrapeCounts.value.new && scrapeCounts.value.again
      ? "again"
      : "new";
  input.value = "";
  field.value = "output_tags";
  previewAfter.value = false;
  clipboardError.value = false;
  hidden.value = finished.value = false;
  failures.value = [];
  dialog.value?.showModal();
}
function close() {
  hidden.value = running.value;
  dialog.value?.close();
  if (!running.value) items.value = [];
}
defineExpose({ open, running });

async function enqueue(key: string, body: Parameters<typeof submit>[0]) {
  const intent = keys.get(key) ?? newIntentKey();
  keys.set(key, intent);
  await submit(body, intent);
  keys.delete(key);
}
async function apply(group: MediaItem[]) {
  const item = group[0];
  const ids = group.map((row) => row.id).sort();
  switch (action.value) {
    case "scrape":
      await enqueue("scrape:" + JSON.stringify(ids), {
        kind: "scrape",
        media_ids: ids,
      });
      break;
    case "edit": {
      const updated = additions(item, field.value, values.value);
      if (updated)
        await request("/media/" + encodeURIComponent(item.id) + "/review", {
          method: "PUT",
          body: JSON.stringify({
            revision: item.revision,
            fields: { [field.value]: updated },
            unlock: [],
          }),
        });
      break;
    }
    case "reset": {
      const plan = item.activity_plan_id!;
      await enqueue("reset:" + plan + ":" + previewAfter.value, {
        kind: "reset_organize",
        plan_id: plan,
        preview: previewAfter.value,
      });
      break;
    }
    case "cancel": {
      const path = "/jobs/" + encodeURIComponent(item.activity_job_id!);
      const { job, steps } = await request<{ job: Job; steps?: { name: string; status: string }[] }>(path);
      const payload = job.payload as Metadata;
      if (job.status !== "queued" && job.status !== "running")
        throw Error("任务已结束，请刷新后重试");
      if (job.kind === "scrape") {
        const members = payload.media_ids;
        if (
          !Array.isArray(members) ||
          ids.some((id) => !members.includes(id))
        )
          throw Error("任务条目已变化，请刷新后重试");
        const settled = new Set(steps?.filter(step => ["succeeded", "failed", "cancelled"].includes(step.status)).map(step => step.name));
        if (members.some(id => !settled.has(id) && !ids.includes(id)))
          throw Error("该刮削任务还包含未选条目，请选中批次中所有未完成的条目后再取消");
      } else if (
        job.kind !== "organize" ||
        group.length !== 1 ||
        !item.activity_plan_id ||
        payload.plan_id !== item.activity_plan_id
      ) {
        throw Error("任务已变化，请刷新后重试");
      }
      if (disposed || !session.value) return;
      if (!job.cancel_requested)
        await request(path + "/cancel", { method: "POST" });
      break;
    }
  }
}
function groupsFor(rows: MediaItem[]) {
  if (action.value === "cancel") {
    const groups = new Map<string, MediaItem[]>();
    for (const row of rows) {
      const id = row.activity_job_id!;
      if (!groups.has(id)) groups.set(id, []);
      groups.get(id)!.push(row);
    }
    return [...groups.values()];
  }
  const size = action.value === "scrape" ? 500 : 1;
  const groups: MediaItem[][] = [];
  for (let i = 0; i < rows.length; i += size)
    groups.push(rows.slice(i, i + size));
  return groups;
}
async function run() {
  if (!canRun.value || running.value || finished.value) return;
  if (action.value === "copy") {
    const list = items.value;
    try {
      await navigator.clipboard.writeText(identifiers.value);
      if (disposed || list !== items.value) return;
      toast.success("已复制所选标识。");
      close();
    } catch {
      if (disposed || list !== items.value) return;
      clipboardError.value = true;
      dialog.value?.querySelector("textarea")?.select();
    }
    return;
  }
  processed.value = success.value = 0;
  running.value = true;
  const selectedAtStart = selected.value;
  try {
    for (const group of groupsFor(eligible.value)) {
      if (disposed || !session.value) return;
      try {
        await apply(group);
        success.value += group.length;
        for (const row of group) selectedAtStart.delete(row.id);
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        for (const row of group)
          failures.value.push(row.identifier + " · " + message);
      }
      processed.value += group.length;
    }
  } finally {
    running.value = false;
    finished.value = true;
    if (!disposed && session.value) {
      void cache.invalidateQueries();
      if (hidden.value || !failures.value.length) {
        if (failures.value.length) toast.warning(result.value);
        else toast.success(result.value);
      }
      if (!failures.value.length) close();
    }
  }
}
</script>
<template>
  <button
    v-if="hidden"
    class="batch-status"
    @click="
      hidden = false;
      dialog?.showModal();
    "
  >
    {{ titles[action] }} ·
    {{ running ? processed + " / " + eligible.length : "查看未完成项" }}
    <progress
      v-if="running"
      :aria-label="titles[action]"
      :max="eligible.length"
      :value="processed"
    />
  </button>
  <dialog
    ref="dialog"
    class="confirm-dialog media-batch"
    aria-labelledby="media-batch-heading"
    @cancel.prevent="close"
  >
    <h2 id="media-batch-heading">{{ titles[action] }}</h2>
    <template v-if="!running && !finished">
      <template v-if="action === 'scrape'">
        <fieldset>
          <legend>刮削范围</legend>
          <label
            v-for="option in scopes"
            :key="option.id"
            class="checkbox-label"
          >
            <input
              type="radio"
              name="batch-scope"
              :value="option.id"
              :disabled="!scrapeCounts[option.id]"
              v-model="scope"
            />{{ option.label }}（{{ scrapeCounts[option.id] }} 项）
          </label>
        </fieldset>
        <p>更新来源资料，保留手动审阅的字段。文件位置不变。</p>
      </template>
      <template v-else-if="action === 'edit'">
        <fieldset>
          <legend>追加到</legend>
          <label class="checkbox-label"
            ><input
              type="radio"
              v-model="field"
              value="output_tags"
            />标签</label
          >
          <label class="checkbox-label"
            ><input
              type="radio"
              v-model="field"
              value="genre_norm"
            />规范分类</label
          >
        </fieldset>
        <label
          >新增内容<textarea
            v-model="input"
            rows="3"
            placeholder="用逗号或换行分隔"
          />
        </label>
        <p>
          保留已有值，跳过重复值。修改会保存为手动审阅结果，下次整理时写入 NFO。
        </p>
      </template>
      <template v-else-if="action === 'copy'">
        <label
          >标识列表（已去重）<textarea
            readonly
            :value="identifiers"
            rows="6"
            @focus="($event.target as HTMLTextAreaElement).select()"
          />
        </label>
        <p v-if="clipboardError" role="alert">
          无法访问剪贴板，请在文本框中手动复制。
        </p>
      </template>
      <template v-else-if="action === 'reset'">
        <p>
          结束未完成的整理，核对并清理暂存文件。保留源文件和审阅资料。文件已写入最终位置时无法重置。
        </p>
        <label class="checkbox-label"
          ><input
            type="checkbox"
            v-model="previewAfter"
          />重置后按当前设置重新生成预览</label
        >
      </template>
      <p v-else>
        选中批次中所有未完成的条目可取消剩余刮削。已提交的整理任务继续执行，除非也选中该整理任务。
      </p>
      <p role="status">可处理 {{ eligible.length }} / {{ items.length }} 项</p>
    </template>
    <div v-else-if="running">
      <p role="status">已处理 {{ processed }} / {{ eligible.length }} 项</p>
      <p class="small">可以切换页面，处理完成前请保持应用打开。</p>
      <progress
        :aria-label="titles[action]"
        :max="eligible.length"
        :value="processed"
      />
    </div>
    <p v-else role="status">{{ result }}</p>
    <details v-if="skipped.length">
      <summary>跳过 {{ skipped.length }} 项</summary>
      <ul>
        <li v-for="(line, i) in skipped" :key="i">{{ line }}</li>
      </ul>
    </details>
    <ul v-if="failures.length" class="text-danger" role="alert">
      <li v-for="(line, i) in failures" :key="i">{{ line }}</li>
    </ul>
    <div class="dialog-actions">
      <button @click="close">
        {{ running ? "在后台继续" : finished ? "关闭" : "返回" }}
      </button>
      <button
        v-if="!running && !finished"
        class="primary"
        :disabled="!canRun"
        @click="run"
      >
        {{ commands[action] }}
      </button>
      <button
        v-if="finished && action !== 'edit'"
        @click="
          close();
          navigate('/jobs');
        "
      >
        查看任务
      </button>
    </div>
  </dialog>
</template>
<style scoped>
.media-batch fieldset {
  padding: 0;
  border: 0;
  display: grid;
  gap: var(--space-2);
}
.media-batch legend {
  margin-bottom: var(--space-2);
}
.media-batch label {
  cursor: pointer;
}
.media-batch textarea,
progress {
  width: 100%;
}
.media-batch ul {
  max-height: 25dvh;
  overflow: auto;
  overflow-wrap: anywhere;
  padding-inline-start: var(--space-5);
}
.batch-status {
  margin-bottom: var(--space-4);
  flex-wrap: wrap;
  max-width: 100%;
}
</style>
