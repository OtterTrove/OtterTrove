<script setup lang="ts">
import { ref } from "vue";
import { request } from "../api";
import DirectoryBranch from "./DirectoryBranch.vue";
import AppIcon from "./AppIcon.vue";
const props = defineProps<{
  label: string;
  desktop: boolean;
  local: boolean;
}>();
const path = defineModel<string>({ required: true });
const tree = ref(false),
  picking = ref(false),
  loading = ref(false),
  error = ref(""),
  roots = ref<{ name: string; path: string }[]>();
function select(value: string) {
  path.value = value;
  tree.value = false;
  error.value = "";
}
async function browse() {
  if (props.desktop) return;
  tree.value = !tree.value;
  error.value = "";
  if (!tree.value || roots.value || loading.value) return;
  loading.value = true;
  try {
    roots.value = await request("/directories");
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
  } finally {
    loading.value = false;
  }
}
async function pick() {
  picking.value = true;
  error.value = "";
  try {
    const value = props.desktop
      ? await (
          await import("@tauri-apps/api/core")
        ).invoke<string | null>("choose_directory")
      : await request<string | null>("/directories/pick", { method: "POST" });
    if (value) select(value);
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
  } finally {
    picking.value = false;
  }
}
</script>
<template>
  <div class="directory-field">
    <label
      >{{ label
      }}<input
        required
        v-model="path"
        :placeholder="desktop ? '请输入本机绝对路径' : '请输入服务端绝对路径'"
    /></label>
    <div class="directory-actions">
      <button
        v-if="desktop || local"
        type="button"
        :disabled="picking"
        @click="pick"
      >
        <AppIcon name="media" />{{ picking ? "等待选择…" : "选择本机文件夹…" }}
      </button>
      <button
        v-if="!desktop"
        type="button"
        :aria-expanded="tree"
        @click="browse"
      >
        {{ tree ? "收起目录树" : "浏览服务器目录" }}
      </button>
    </div>
    <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
    <section
      v-if="!desktop && tree"
      class="directory-tree"
      :aria-label="label + '目录树'"
    >
      <p v-if="loading" role="status">正在读取… <progress aria-label="读取根目录"/></p>
      <ul v-else-if="roots?.length">
        <DirectoryBranch
          v-for="entry in roots"
          :key="entry.path"
          :entry="entry"
          @select="select"
        />
      </ul>
      <p v-else-if="!error" class="muted">
        没有可浏览的根目录，请手动填写路径。
      </p>
    </section>
  </div>
</template>
<style>
.directory-field {
  display: grid;
  gap: var(--space-3);
  min-width: 0;
}
.directory-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-3);
}
.directory-tree {
  padding: var(--space-4);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  max-height: 22rem;
  overflow: auto;
  background: var(--surface);
}
.directory-tree ul {
  list-style: none;
  margin: 0;
  padding: 0;
}
.directory-tree ul ul {
  margin-inline-start: 1rem;
  border-inline-start: 1px solid var(--border);
  padding-inline-start: 0.5rem;
}
.directory-row {
  display: flex;
  align-items: center;
  gap: 0.25rem;
}
.directory-row button {
  border: 0;
  background: transparent;
  box-shadow: none;
  min-height: 2rem;
}
.directory-row button:hover {
  background: var(--surface-hover, var(--disabled-bg));
}
.directory-row .directory-expand {
  padding: 0;
  width: 2rem;
  flex: none;
}
.directory-row .directory-name {
  justify-content: flex-start;
  text-align: start;
  overflow-wrap: anywhere;
  padding: 0.25rem;
}
.directory-tree li > p {
  margin-inline-start: 2.25rem;
}
</style>
