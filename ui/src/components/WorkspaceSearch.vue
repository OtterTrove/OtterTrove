<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { request, type MediaItem, type Page } from "../api";
import { mediaTitle } from "../domain";
import { navigate, locationState } from "../navigation";
import { sections, sectionKeywords } from "../settingsSections";
import AppIcon from "./AppIcon.vue";
type Choice = { label: string; hint: string; path: string; icon: string };
const routes: Choice[] = [
  {
    label: "工作台",
    hint: "整理进度与下一步",
    path: "/workbench",
    icon: "workbench",
  },
  {
    label: "模拟刮削",
    hint: "Playground · 文件名、番号与元数据预览",
    path: "/playground",
    icon: "playground",
  },
  {
    label: "文件整理",
    hint: "扫描工作目录与审阅",
    path: "/media",
    icon: "list",
  },
  {
    label: "媒体库",
    hint: "浏览已收录影片",
    path: "/library",
    icon: "library",
  },
  {
    label: "待处理媒体",
    hint: "修复分组、核对计划与审阅字段",
    path: "/media?phase=attention",
    icon: "list",
  },
  {
    label: "任务中心",
    hint: "查看进度与运行记录",
    path: "/jobs",
    icon: "jobs",
  },
  {
    label: "数据来源",
    hint: "检测样本与调整优先级",
    path: "/sources",
    icon: "sources",
  },
  {
    label: "设置",
    hint: "工作空间偏好与配置",
    path: "/settings",
    icon: "settings",
  },
  ...sections.map(({ id, title, icon }) => ({
    label: title,
    hint: "设置 · " + (sectionKeywords[id] || title),
    path: "/settings/" + id,
    icon,
  })),
];
const platform = navigator.platform;
function outside(e: MouseEvent) {
  const rect = modal.value?.getBoundingClientRect();
  if (
    rect &&
    (e.clientX < rect.left ||
      e.clientX > rect.right ||
      e.clientY < rect.top ||
      e.clientY > rect.bottom)
  )
    close();
}
const modal = ref<HTMLDialogElement>(),
  input = ref<HTMLInputElement>(),
  open = ref(false),
  query = ref(""),
  selected = ref(0);
const hits = ref<Choice[]>([]),
  status = ref(""),
  retry = ref(0);
const term = computed(() => query.value.trim());
const bytes = new TextEncoder();
const valid = computed(() => bytes.encode(term.value).length <= 200);
const choices = computed(() => {
  const q = term.value.toLocaleLowerCase(),
    destinations = routes.filter(
      (i) => !q || (i.label + " " + i.hint).toLocaleLowerCase().includes(q),
    );
  return [
    ...destinations,
    ...hits.value,
    ...(q && valid.value
      ? [
          {
            label: "在文件整理查看全部匹配",
            hint: term.value,
            path: "/media?q=" + encodeURIComponent(term.value),
            icon: "search",
          },
        ]
      : []),
  ];
});
watch(
  [term, open, retry],
  ([q, show], _, onCleanup) => {
    hits.value = [];
    selected.value = 0;
    status.value = "";
    if (!show || !q) return;
    if (!valid.value) {
      status.value = "搜索词过长，请缩短后重试。";
      return;
    }
    const control = new AbortController();
    status.value = "正在查找媒体…";
    const timer = setTimeout(async () => {
      try {
        const data = await request<Page<MediaItem>>(
          "/media?limit=5&q=" + encodeURIComponent(q),
          { signal: control.signal },
        );
        if (control.signal.aborted) return;
        hits.value = data.items.map((m) => ({
          label: mediaTitle(m),
          hint: m.identifier || "待确认标识",
          path: "/media/" + encodeURIComponent(m.id) + "/review",
          icon: "media",
        }));
        status.value = data.total
          ? "找到 " + data.total + " 个媒体条目"
          : "没有匹配的媒体";
      } catch {
        if (!control.signal.aborted) status.value = "媒体搜索失败。";
      }
    }, 200);
    onCleanup(() => {
      clearTimeout(timer);
      control.abort();
    });
  },
  { flush: "sync" },
);
function show() {
  if (open.value || document.querySelector("dialog[open], .mobile-nav-open"))
    return;
  query.value = "";
  selected.value = 0;
  open.value = true;
  modal.value?.showModal();
  modal.value?.querySelector(".finder-results")?.scrollTo(0, 0);
  input.value?.focus();
}
function close() {
  modal.value?.close();
  open.value = false;
}
function go(choice?: Choice) {
  if (!choice) return;
  close();
  void navigate(choice.path);
}
function step(delta: number) {
  const n = choices.value.length;
  if (n) {
    selected.value = (selected.value + delta + n) % n;
    void nextTick(() =>
      document
        .getElementById("workspace-choice-" + selected.value)
        ?.scrollIntoView({ block: "nearest" }),
    );
  }
}
function shortcut(e: KeyboardEvent) {
  if (
    e.defaultPrevented ||
    e.isComposing ||
    e.repeat ||
    e.altKey ||
    e.shiftKey ||
    !(e.ctrlKey || e.metaKey) ||
    e.key.toLowerCase() !== "k"
  )
    return;
  if (!open.value && document.querySelector("dialog[open]")) return;
  e.preventDefault();
  open.value ? close() : show();
}
function keys(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return;
  if (["ArrowDown", "ArrowUp", "Enter"].includes(e.key)) {
    e.preventDefault();
    e.key === "Enter"
      ? go(choices.value[selected.value])
      : step(e.key === "ArrowDown" ? 1 : -1);
  }
}
watch(locationState, () => {
  if (open.value) close();
});
onMounted(() => window.addEventListener("keydown", shortcut));
onUnmounted(() => window.removeEventListener("keydown", shortcut));
</script>
<template>
  <button
    type="button"
    class="workspace-finder"
    aria-label="搜索媒体与页面"
    aria-haspopup="dialog"
    @click="show"
  >
    <AppIcon name="search" /><span>搜索工作空间</span
    ><kbd>{{ /Mac/i.test(platform) ? "⌘ K" : "Ctrl K" }}</kbd>
  </button>
  <dialog
    ref="modal"
    class="confirm-dialog finder-dialog"
    aria-label="搜索工作空间"
    @close="open = false"
    @click="$event.target === modal && outside($event)"
  >
    <div class="finder-input">
      <AppIcon name="search" /><input
        ref="input"
        v-model="query"
        role="combobox"
        aria-expanded="true"
        aria-autocomplete="list"
        aria-label="输入标识、标题或页面名"
        aria-controls="workspace-choices"
        :aria-activedescendant="
          choices.length ? 'workspace-choice-' + selected : undefined
        "
        placeholder="输入标识、标题或页面名"
        @keydown="keys"
      /><button aria-label="关闭搜索" @click="close">
        <AppIcon name="close" />
      </button>
    </div>
    <progress v-if="status==='正在查找媒体…'" aria-label="查找媒体"/>
    <div
      id="workspace-choices"
      role="listbox"
      aria-label="搜索结果"
      class="finder-results"
    >
      <div
        v-for="(c, i) in choices"
        :key="c.path"
        :id="'workspace-choice-' + i"
        role="option"
        :aria-selected="selected === i"
        @pointermove="selected = i"
        @mousedown.prevent
        @click="go(c)"
      >
        <AppIcon :name="c.icon" />
        <div>
          <strong>{{ c.label }}</strong
          ><small v-if="c.hint !== c.label">{{ c.hint }}</small>
        </div>
      </div>
    </div>
    <footer>
      <span role="status">{{ status || "搜索文件整理条目、页面或设置" }}</span
      ><button v-if="status === '媒体搜索失败。'" @click="retry++">重试</button
      ><small>↑ ↓ 选择 · Enter 打开</small>
    </footer>
  </dialog>
</template>
<style scoped>
.workspace-finder {
  margin-inline-start: auto;
  gap: 8px;
  border-color: var(--border);
  color: var(--muted);
  background: var(--surface);
}
kbd {
  margin-inline-start: 16px;
  font: var(--text-xs)/1.4 var(--font-ui);
  border: 1px solid var(--border);
  padding: 1px 5px;
  border-radius: 4px;
}
dialog.finder-dialog {
  padding: 0;
  width: min(36rem, 92vw);
  max-height: 80dvh;
  overflow: auto;
}
.finder-input,
.finder-dialog footer,
.finder-results [role="option"] {
  display: flex;
  align-items: center;
  gap: 12px;
}
.finder-input {
  padding: 12px 16px;
  border-bottom: 1px solid var(--border);
}
.finder-input input {
  flex: 1;
  border: 0;
  min-width: 0;
}
.finder-input button {
  border: 0;
}
.finder-results {
  padding: 6px;
  overflow: auto;
  max-height: 48dvh;
}
.finder-results [role="option"] {
  min-height: var(--touch-h);
  padding: 8px 12px;
  cursor: pointer;
  border-radius: var(--radius-sm);
}
.finder-results [aria-selected="true"] {
  background: var(--selected);
  color: var(--foreground-link);
}
.finder-results [role="option"] > .app-icon {
  color: var(--muted);
}
.finder-results [aria-selected="true"] > .app-icon {
  color: var(--foreground-link);
}
.finder-results strong,
.finder-results small {
  display: block;
  overflow-wrap: anywhere;
}
.finder-results small,
footer {
  color: var(--muted);
}
.finder-dialog footer {
  padding: 10px 16px;
  border-top: 1px solid var(--border);
  font-size: var(--text-xs);
  justify-content: space-between;
}
@media (max-width: 759px) {
  .workspace-finder {
    border: 0;
  }
  .workspace-finder span,
  .workspace-finder kbd,
  .finder-dialog footer small {
    display: none;
  }
}
</style>
