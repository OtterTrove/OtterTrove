<script setup lang="ts">
import { ref, watch, onBeforeUnmount } from "vue";
import { useToast } from "./toast";
const toast = useToast();
import { ApiError, request, type Detail, type Media } from "./api";
const props = defineProps<{ detail: Detail; disabled?: boolean }>();
const emit = defineEmits<{
  saved: [media: Media[]];
  dirty: [value: boolean];
}>();
const error = ref(""),
  busy = ref(false),
  dirty = ref(false);
const rows = ref<
  {
    file_id: string;
    group: number | null;
    disc: number | null;
    language: string | null;
  }[]
>([]);
let baselineId = "";
let revision = 0;
function reset() {
  rows.value = props.detail.files.map((file) => ({
    file_id: file.id,
    group: file.presence === "excluded" ? null : 0,
    disc: file.disc ?? null,
    language: file.language ?? null,
  }));
  revision = props.detail.media.revision;
  dirty.value = false;
  error.value = "";
}
watch(
  () => props.detail,
  (value) => {
    if (value.media.id !== baselineId) {
      baselineId = value.media.id;
      reset();
    } else if (!dirty.value) reset();
  },
  { immediate: true },
);
watch(dirty, (value) => emit("dirty", value));
onBeforeUnmount(() => emit("dirty", false));
async function save(report?: (detail: string) => void) {
  if (props.disabled || busy.value) return false;
  busy.value = true;
  error.value = "";
  try {
    const media = await request<Media[]>(
      `/media/${props.detail.media.id}/files`,
      {
        method: "PUT",
        body: JSON.stringify({
          revision,
          files: rows.value.map((row) => ({
            ...row,
            language: row.language?.trim() || null,
          })),
        }),
      },
    );
    dirty.value = false;
    emit("saved", media);
    return true;
  } catch (cause) {
    const detail = cause instanceof Error ? cause.message : String(cause);
    if (report) report("保存分组失败：" + detail);
    else if (cause instanceof ApiError && [400, 409].includes(cause.status))
      error.value = detail;
    else toast.failed("保存分组", cause);
    return false;
  } finally {
    busy.value = false;
  }
}
defineExpose({ save, discard: reset });
</script>
<template>
  <section class="grouping-editor">
    <p class="context-note">
      版本组 0 保留当前条目，其他版本从 1 开始编号。组内片号须连续。排除文件只解除关联，原文件保留。
    </p>
    <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
    <p
      v-if="dirty && detail.media.revision !== revision"
      class="feedback warning"
    >
      条目版本已更新。请核对后放弃并重新分配；本次草稿仍保留。
    </p>
    <form @submit.prevent="save()" @input="dirty = true" @change="dirty = true">
      <fieldset
        v-for="(row, index) in rows"
        :key="row.file_id"
        :disabled="disabled || busy"
        class="file-assignment"
      >
        <legend class="path">{{ detail.files[index]?.path }}</legend>
        <div class="file-meta">
          <span>{{
            detail.files[index]?.kind === "video" ? "视频" : "字幕"
          }}</span
          ><span>{{
            detail.files[index]?.presence === "missing"
              ? "文件缺失"
              : detail.files[index]?.presence === "excluded"
                ? "已排除"
                : "已索引"
          }}</span>
        </div>
        <div class="file-assignment-grid">
          <label
            >版本组<input
              v-model.number="row.group"
              type="number"
              min="0"
              max="999"
              :disabled="row.group === null"
            /></label
          ><label
            >片号<input
              :value="row.disc ?? ''"
              type="number"
              min="0"
              max="999"
              :disabled="row.group === null"
              @input="
                row.disc =
                  ($event.target as HTMLInputElement).value === ''
                    ? null
                    : Number(($event.target as HTMLInputElement).value)
              " /></label
          ><label
            >字幕语言<input
              v-model="row.language"
              :disabled="row.group === null"
              maxlength="16"
              placeholder="zh-CN / ja / en"
          /></label>
        </div>
        <label class="checkbox-label"
          ><input
            type="checkbox"
            :checked="row.group === null"
            @change="
              row.group = ($event.target as HTMLInputElement).checked ? null : 0
            "
          />排除文件关联</label
        >
      </fieldset>
      <div class="save-bar">
        <span class="muted small">{{
          dirty ? "分组有未保存修改" : "全部关联文件均在清单中"
        }}</span>
        <div class="heading-actions">
          <button type="button" :disabled="busy || !dirty" @click="reset">
            放弃分组修改</button
          ><button class="primary" :disabled="disabled || busy || !dirty">
            {{ busy ? "正在保存…" : "保存文件分组" }}
          </button>
        </div>
      </div>
    </form>
  </section>
</template>
