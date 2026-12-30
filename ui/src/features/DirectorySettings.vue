<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  request,
  requestResponse,
  type MediaLibrary,
  type WorkDirectory,
} from "../api";
import AppIcon from "../components/AppIcon.vue";
import DirectoryField from "../components/DirectoryField.vue";
import AppSelect from "../components/AppSelect.vue";
import SettingsPanelHeader from "../components/SettingsPanelHeader.vue";
import { useSessionEnabled } from "../session";
import { useToast } from "../toast";

const props = defineProps<{
  media: boolean;
  desktop: boolean;
  local: boolean;
}>();
const sessionEnabled = useSessionEnabled();
const cache = useQueryClient();
const toast = useToast();
const resource = computed(() =>
  props.media ? "media-libraries" : "work-directories",
);
const title = computed(() => (props.media ? "媒体库" : "工作目录"));
const rows = useQuery({
  enabled: sessionEnabled,
  queryKey: computed(() => [resource.value]),
  queryFn: () =>
    request<(WorkDirectory | MediaLibrary)[]>("/" + resource.value),
});
const entry = ref<{ id: string; name: string; path: string }>();
const removal = ref<WorkDirectory | MediaLibrary>();
const replacement = ref("");
const removingDefault = computed(
  () =>
    removal.value && "is_default" in removal.value && removal.value.is_default,
);
const alternatives = computed(() =>
  (rows.data.value ?? []).filter((row) => row.id !== removal.value?.id),
);
const removeDialog = ref<HTMLDialogElement>();
const nameInput = ref<HTMLInputElement>();
const panelHeader = ref<InstanceType<typeof SettingsPanelHeader>>();
let editorTrigger: HTMLElement | undefined;
const busy = ref(false);
const error = ref("");

async function edit(event: MouseEvent, row?: WorkDirectory | MediaLibrary) {
  error.value = "";
  editorTrigger = event.currentTarget as HTMLElement;
  entry.value = row
    ? { id: row.id, name: row.name, path: row.path }
    : { id: "", name: "", path: "" };
  await nextTick();
  nameInput.value?.focus();
}
async function closeEditor() {
  entry.value = undefined;
  error.value = "";
  await focusEditorTrigger();
}
async function focusEditorTrigger() {
  await nextTick();
  if (
    editorTrigger instanceof HTMLButtonElement &&
    editorTrigger.isConnected &&
    !editorTrigger.disabled
  )
    editorTrigger.focus();
  else panelHeader.value?.focus();
}
async function refresh() {
  for (const key of [
    resource.value,
    "library-movies",
    "media",
    "workbench",
    "settings",
    "jobs",
  ]) {
    void cache.invalidateQueries({ queryKey: [key] });
  }
}
async function save() {
  if (!entry.value || busy.value) return;
  const { id, name, path } = entry.value;
  busy.value = true;
  error.value = "";
  try {
    await request("/" + resource.value + (id ? "/" + id : ""), {
      method: id ? "PUT" : "POST",
      body: JSON.stringify({ name, path: path.trim() }),
    });
    entry.value = undefined;
    await refresh();
    toast.info(
      id
        ? `${title.value}已更新。`
        : props.media
          ? "媒体库已添加，索引已加入队列。"
          : "工作目录已添加。",
    );
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = false;
    if (!entry.value) await focusEditorTrigger();
  }
}
async function setDefault(row: MediaLibrary) {
  busy.value = true;
  try {
    await requestResponse(`/media-libraries/${row.id}/default`, {
      method: "PUT",
    });
    await refresh();
    toast.info(`已将「${row.name}」设为默认媒体库。`);
  } catch (cause) {
    toast.failed("设置默认媒体库", cause);
  } finally {
    busy.value = false;
  }
}
function confirmRemoval(row: MediaLibrary | WorkDirectory) {
  removal.value = row;
  replacement.value = "";
  error.value = "";
  removeDialog.value?.showModal();
}
async function remove() {
  if (!removal.value || busy.value) return;
  const id = removal.value.id;
  busy.value = true;
  error.value = "";
  try {
    await requestResponse(`/${resource.value}/${id}`, {
      method: "DELETE",
      ...(props.media
        ? {
            body: JSON.stringify({ replacement_id: replacement.value || null }),
          }
        : {}),
    });
    const foreground=removeDialog.value?.open;
    removeDialog.value?.close();
    if (entry.value?.id === id) entry.value = undefined;
    await refresh();
    toast.info(`已移除${title.value}。`);
    if(foreground) panelHeader.value?.focus();
  } catch (cause) {
    if(!removeDialog.value?.open) toast.failed("移除目录",cause);
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <section class="settings-content">
    <SettingsPanelHeader
      ref="panelHeader"
      :title="title"
      :icon="media ? 'grid' : 'media'"
    >
      <button
        class="primary"
        type="button"
        :disabled="busy"
        @click="edit($event)"
      >
        <AppIcon name="plus" />添加{{ title }}
      </button>
    </SettingsPanelHeader>
    <form v-if="entry" class="directory-editor" @submit.prevent="save">
      <h3 class="settings-group-title">
        {{ entry.id ? "编辑" + title : "新建" + title }}
      </h3>
      <fieldset class="settings-fields" :disabled="busy">
        <label
          >{{ title }}名称<input
            ref="nameInput"
            v-model="entry.name"
            :required="media"
            :placeholder="media ? '例如主媒体库' : '默认使用目录名'"
        /></label>
        <DirectoryField
          v-model="entry.path"
          :label="title + '路径'"
          :desktop="desktop"
          :local="local"
        />
        <p v-if="entry.id" class="muted">
          更改路径后使用新位置，原目录及文件保留。
        </p>
      </fieldset>
      <p v-if="error && !removal" class="feedback error" role="alert">
        {{ error }}
      </p>
      <div class="dialog-actions">
        <button type="button" :disabled="busy" @click="closeEditor">
          取消
        </button>
        <button class="primary" :disabled="busy" type="submit">
          {{ busy ? "保存中…" : "保存目录" }}
        </button>
      </div>
    </form>
    <div
      v-if="rows.isPending.value"
      class="skeleton-list"
      aria-label="正在读取目录"
    >
      <div v-for="n in 3" :key="n" />
    </div>
    <div v-else-if="rows.error.value" class="feedback error">
      <span role="alert">{{ rows.error.value.message }}</span>
      <button type="button" @click="rows.refetch()">重试</button>
    </div>
    <div v-else-if="!rows.data.value?.length && !entry" class="settings-empty">
      <AppIcon name="media" />
      <p>尚未添加{{ title }}。</p>
    </div>
    <ul v-if="rows.data.value?.length" class="directory-list">
      <li v-for="row in rows.data.value" :key="row.id" class="directory-record">
        <div class="directory-copy">
          <h3 class="settings-group-title">
            {{ row.name }}
            <small
              v-if="'is_default' in row && row.is_default"
              class="directory-default"
              >默认输出</small
            >
          </h3>
          <p class="path" dir="auto">{{ row.path }}</p>
        </div>
        <div class="directory-record-actions">
          <button
            v-if="'is_default' in row && !row.is_default"
            type="button"
            :disabled="busy"
            @click="setDefault(row)"
          >
            设为默认
          </button>
          <button type="button" :disabled="busy" @click="edit($event, row)">
            编辑
          </button>
          <button
            type="button"
            class="directory-remove"
            :disabled="busy"
            @click="confirmRemoval(row)"
          >
            移除
          </button>
        </div>
      </li>
    </ul>
    <dialog
      ref="removeDialog"
      class="confirm-dialog"
      aria-labelledby="remove-directory-title"
      aria-describedby="remove-directory-help"

      @close="
        removal = undefined;
        error = '';
      "
    >
      <progress v-if="busy" aria-label="移除目录登记"/>
      <h2 id="remove-directory-title">移除{{ title }}</h2>
      <p id="remove-directory-help">
        解除「{{ removal?.name }}」的登记。磁盘文件和任务记录会保留。
      </p>
      <label v-if="removingDefault && alternatives.length"
        >接替的默认媒体库
        <AppSelect
          v-model="replacement"
          label="接替的默认媒体库"
          :options="[
            { value: '', label: '请选择' },
            ...alternatives.map((row) => ({ value: row.id, label: row.name })),
          ]"
        />
      </label>
      <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
      <div class="dialog-actions">
        <button
          type="button"
          autofocus
          @click="removeDialog?.close()"
        >
          {{busy?"后台继续移除":"取消"}}
        </button>
        <button
          type="button"
          class="danger"
          :disabled="
            busy || !!(removingDefault && alternatives.length && !replacement)
          "
          @click="remove"
        >
          移除
        </button>
      </div>
    </dialog>
  </section>
</template>

<style scoped>
.directory-editor {
  display: grid;
  gap: var(--space-4);
  background: var(--subtle);
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
  padding: var(--space-4);
  margin-block-end: var(--space-5);
}
.directory-editor .settings-fields {
  gap: var(--space-4);
}
.directory-editor .feedback {
  margin: 0;
}
.directory-list {
  list-style: none;
  padding: 0;
  margin: 0;
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
}
.directory-record {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--space-3) var(--space-5);
  padding: var(--space-4);
}
.directory-record + .directory-record {
  border-block-start: 1px solid var(--hairline);
}
.directory-copy {
  display: grid;
  gap: var(--space-2);
  overflow-wrap: anywhere;
}
.directory-copy .path {
  color: var(--muted);
}
.directory-default {
  display: inline-block;
  margin-inline-start: var(--space-2);
  padding-inline: var(--space-3);
  color: var(--foreground-link);
  background: var(--selected);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
  font-weight: var(--weight-medium);
}
.directory-record-actions {
  display: flex;
  gap: var(--space-2) var(--space-3);
  flex-wrap: wrap;
}
.directory-remove:enabled:hover {
  background: var(--danger-soft);
  border-color: var(--danger);
  color: var(--danger);
}
.confirm-dialog > label + .dialog-actions {
  margin-block-start: var(--space-5);
}
@container settings-panel (max-width: 36rem) {
  .directory-record {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
