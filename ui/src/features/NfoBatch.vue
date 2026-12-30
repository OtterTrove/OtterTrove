<script setup lang="ts">
import { computed, ref, onMounted } from "vue";
import { request, submit, type MediaLibrary, type NfoSelection } from "../api";
import { newIntentKey } from "../intent";
import { useToast } from "../toast";
import { navigate } from "../navigation";
import { formatDate } from "../domain";
const props = defineProps<{
  libraries: MediaLibrary[];
  current: string;
  auto: boolean;
}>();
const toast = useToast();
const dialog = ref<HTMLDialogElement>(),
  ids = ref<string[]>([]),
  selection = ref<NfoSelection["selection"]>();
const error = ref(""),
  busy = ref(false),
  count = ref(0);
const counts = ref<Record<string, number>>({});
const total = computed(() =>
  selection.value
    ? count.value
    : ids.value.reduce((n, k) => n + (counts.value[k] ?? 0), 0),
);
let intent: { body: string; key: string } | undefined;
async function open(sel?: NfoSelection["selection"], n = 0) {
  if (busy.value) return;
  error.value = "";
  selection.value = sel;
  ids.value = !sel && props.current ? [props.current] : [];
  count.value = n;
  dialog.value?.showModal();
  if (!sel) {
    counts.value = {};
    await Promise.all(
      props.libraries.map(async (lib) => {
        try {
          const data = await request<{ total: number }>(
            "/library-movies?limit=1&library_id=" + encodeURIComponent(lib.id),
          );
          counts.value[lib.id] = data.total;
        } catch (e) {
          error.value = (e as Error).message;
        }
      }),
    );
  }
}
async function preview() {
  const body = JSON.stringify(
    selection.value
      ? { selection: selection.value }
      : { library_ids: ids.value },
  );
  if (intent?.body !== body) intent = { body, key: newIntentKey() };
  busy.value = true;
  error.value = "";
  try {
    const data = await request<{ job_id: string }>("/nfo-mappings/previews", {
      method: "POST",
      headers: { "Idempotency-Key": intent.key },
      body,
    });
    intent = undefined;
    const foreground = dialog.value?.open;
    dialog.value?.close();
    toast.info("已提交 NFO 字段映射预览。");
    if (foreground)
      await navigate("/jobs/" + data.job_id + "?kind=preview_nfo_mappings");
  } catch (e) {
    error.value = (e as Error).message;
    if (!dialog.value?.open) toast.failed("提交任务", e);
  } finally {
    busy.value = false;
  }
}
async function refresh(id: string) {
  busy.value = true;
  error.value = "";
  try {
    const job = await submit(
      { kind: "index_library", media_library_id: id },
      newIntentKey(),
    );
    const foreground = dialog.value?.open;
    dialog.value?.close();
    toast.info("已提交媒体库刷新任务。");
    if (foreground) await navigate("/jobs/" + job.job_id);
  } catch (e) {
    error.value = (e as Error).message;
    if (!dialog.value?.open) toast.failed("提交任务", e);
  } finally {
    busy.value = false;
  }
}
onMounted(() => {
  if (props.auto) {
    void open();
    void navigate("/library", true);
  }
});
defineExpose({ open });
</script>
<template>
  <dialog
    ref="dialog"
    class="confirm-dialog batch"
    aria-labelledby="mapping-heading"
  >
    <h2 id="mapping-heading">应用字段映射</h2>
    <p v-if="selection">将预览已选的 {{ count }} 部影片，包含分盘 NFO。</p>
    <template v-else>
      <p>处理勾选媒体库中的全部已索引影片，忽略当前搜索和筛选条件。</p>
      <div v-for="l in libraries" :key="l.id" class="lib">
        <label class="checkbox-label"
          ><input
            type="checkbox"
            v-model="ids"
            :value="l.id"
            :disabled="busy"
          />
          <span
            >{{ l.name }} · {{ counts[l.id] ?? "…" }} 部<small>{{
              l.last_indexed
                ? "上次刷新 " + formatDate(l.last_indexed)
                : "尚未刷新"
            }}</small
            ><small v-if="l.index_error" class="text-danger">{{
              l.index_error
            }}</small></span
          ></label
        >
        <button class="text-action" :disabled="busy" @click="refresh(l.id)">
          刷新
        </button>
      </div>
      <progress
        v-if="Object.keys(counts).length < libraries.length && !error"
        :value="Object.keys(counts).length"
        :max="libraries.length"
        aria-label="读取媒体库影片数"
      />
      <p v-if="!libraries.length">尚未添加媒体库。</p>
    </template>
    <p>
      预览只读取 NFO。<button
        type="button"
        class="text-action"
        @click="navigate('/settings/nfo-mappings')"
      >
        管理映射规则
      </button>
    </p>
    <p v-if="error" role="alert" class="feedback error">{{ error }}</p>
    <progress v-if="busy" aria-label="正在提交任务" />
    <div class="dialog-actions">
      <button @click="dialog?.close()">
        {{ busy ? "后台继续提交" : "取消" }}
      </button>
      <button
        class="primary"
        :disabled="busy || !total || ids.some((id) => counts[id] == null)"
        @click="preview"
      >
        {{ busy ? "提交中…" : "预览 " + total + " 部影片" }}
      </button>
    </div>
  </dialog>
</template>
<style scoped>
.lib,
.lib label {
  display: flex;
  align-items: center;
  gap: 12px;
}
.lib {
  padding: 12px 0;
  border-top: 1px solid var(--border);
  justify-content: space-between;
}
.lib label {
  overflow-wrap: anywhere;
  flex: 1;
  min-width: 0;
}
.lib small {
  display: block;
  color: var(--muted);
}
.batch p {
  margin: 16px 0;
}
</style>
