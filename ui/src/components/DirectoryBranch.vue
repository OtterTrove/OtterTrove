<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from "vue";
import { request } from "../api";
import AppIcon from "./AppIcon.vue";
interface Entry {
  name: string;
  path: string;
}
const props = defineProps<{ entry: Entry }>();
const emit = defineEmits<{ select: [path: string] }>();
const open = ref(false),
  busy = ref(false),
  children = shallowRef<Entry[]>(),
  error = ref("");
const batch = 80,
  limit = ref(batch),
  query = ref("");
const filtered = computed(() => {
  const needle = query.value.trim().toLocaleLowerCase();
  const entries = children.value ?? [];
  return needle
    ? entries.filter((e) => e.name.toLocaleLowerCase().includes(needle))
    : entries;
});
const shown = computed(() => filtered.value.slice(0, limit.value));
watch(query, () => {
  limit.value = batch;
});
let controller: AbortController | undefined;
onUnmounted(() => controller?.abort());
async function toggle() {
  open.value = !open.value;
  if (open.value && !children.value) await load();
}
async function load() {
  if (busy.value) return;
  controller = new AbortController();
  busy.value = true;
  error.value = "";
  try {
    children.value = await request<Entry[]>(
      "/directories?path=" + encodeURIComponent(props.entry.path),
      { signal: controller.signal },
    );
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <li>
    <div class="directory-row">
      <button
        type="button"
        class="directory-expand"
        :aria-expanded="open"
        :aria-label="(open ? '收起 ' : '展开 ') + entry.name"
        @click="toggle"
      >
        {{ open ? "▾" : "▸" }}
      </button>
      <button
        type="button"
        class="directory-name"
        :title="entry.path"
        @click="emit('select', entry.path)"
      >
        <AppIcon name="media" />{{ entry.name }}
      </button>
    </div>
    <template v-if="open">
      <p v-if="busy" class="muted small" role="status">正在读取… <progress aria-label="读取子目录"/></p>
      <p v-else-if="error" class="feedback error" role="alert">
        {{ error }} <button type="button" @click="load">重试读取</button>
      </p>
      <template v-else-if="children?.length">
        <div v-if="children.length > batch" class="directory-filter">
          <input
            type="search"
            v-model="query"
            :aria-label="'筛选 ' + entry.name + ' 的子目录'"
            placeholder="筛选当前层目录"
            @keydown.enter.prevent
          />
          <small aria-live="polite"
            >{{ shown.length }} / {{ filtered.length }} 个子目录</small
          >
        </div>
        <ul>
          <DirectoryBranch
            v-for="child in shown"
            :key="child.path"
            :entry="child"
            @select="emit('select', $event)"
          />
        </ul>
        <p v-if="!filtered.length" class="muted small">此层没有匹配的目录。</p>
        <button
          v-if="shown.length < filtered.length"
          type="button"
          class="text-action"
          @click="limit += batch"
        >
          显示更多目录
        </button>
      </template>
      <p v-else class="muted small">没有子目录</p>
    </template>
  </li>
</template>

<style scoped>
.directory-filter {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  margin: 0.4rem 0 0.4rem 1rem;
}
.directory-filter input {
  width: min(100%, 18rem);
}
.directory-filter small {
  color: var(--muted);
}
</style>
