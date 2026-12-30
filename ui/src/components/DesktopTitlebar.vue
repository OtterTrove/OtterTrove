<script setup lang="ts">
import { getCurrentWindow } from "@tauri-apps/api/window";
import { onMounted, onUnmounted, ref } from "vue";
import AppIcon from "./AppIcon.vue";
import { useToast } from "../toast";

defineProps<{ title: string; homeAvailable: boolean }>();
defineEmits<{ home: [] }>();

const appWindow = getCurrentWindow();
const toast = useToast();
const maximized = ref(false);
let unlisten: (() => void) | undefined;
let active = true;

async function updateWindowState() {
  maximized.value = await appWindow.isMaximized();
}

async function run(action: () => Promise<void>) {
  try {
    await action();
  } catch {
    if (active) toast.error("无法操作窗口，请重试。");
  }
}

onMounted(() => {
  void run(async () => {
    const stop = await appWindow.onResized(() => void run(updateWindowState));
    if (!active) {
      stop();
      return;
    }
    unlisten = stop;
    await updateWindowState();
  });
});

onUnmounted(() => {
  active = false;
  unlisten?.();
});
</script>

<template>
  <header class="desktop-titlebar" aria-label="窗口标题栏">
    <component
      :is="homeAvailable ? 'a' : 'div'"
      class="desktop-titlebar-brand"
      :href="homeAvailable ? '#/workbench' : undefined"
      :aria-label="homeAvailable ? '片獭工作台' : undefined"
      :data-tauri-drag-region="homeAvailable ? undefined : ''"
      @click.prevent="homeAvailable && $emit('home')"
    >
      <span class="desktop-titlebar-logo">
        <img
          class="brand-symbol"
          src="/brand.png"
          width="36"
          height="36"
          alt=""
          draggable="false"
        />
      </span>
      <span class="desktop-titlebar-name">{{ title }}</span>
    </component>
    <div class="desktop-titlebar-drag" data-tauri-drag-region></div>
    <div class="desktop-titlebar-controls" role="group" aria-label="窗口控制">
      <button
        type="button"
        aria-label="最小化窗口"
        title="最小化"
        @click="run(() => appWindow.minimize())"
      >
        <AppIcon name="minimize" />
      </button>
      <button
        type="button"
        :aria-label="maximized ? '还原窗口' : '最大化窗口'"
        :title="maximized ? '还原' : '最大化'"
        @click="run(() => appWindow.toggleMaximize())"
      >
        <AppIcon :name="maximized ? 'restore' : 'maximize'" />
      </button>
      <button
        type="button"
        class="desktop-titlebar-close"
        aria-label="关闭窗口"
        title="关闭"
        @click="run(() => appWindow.close())"
      >
        <AppIcon name="close" />
      </button>
    </div>
  </header>
</template>

<style scoped>
.desktop-titlebar {
  position: fixed;
  inset: 0 0 auto;
  z-index: var(--z-titlebar);
  display: flex;
  height: var(--desktop-titlebar-h);
  background: var(--sidebar-surface);
  user-select: none;
}
.desktop-titlebar-brand,
.desktop-titlebar-logo {
  display: flex;
  align-items: center;
}
.desktop-titlebar-brand {
  min-width: 0;
  padding-block-start: var(--space-3);
  color: var(--text);
  text-decoration: none;
  font-weight: var(--weight-semibold);
}
.desktop-titlebar-brand > * {
  pointer-events: none;
}
.desktop-titlebar-brand:focus-visible {
  outline-offset: calc(-1 * var(--focus-width));
}
.desktop-titlebar-logo {
  flex: 0 0 calc(var(--nav-compact-w) - var(--space-2));
  justify-content: center;
}
.desktop-titlebar-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.desktop-titlebar-drag {
  flex: 1 1 var(--space-7);
}
.desktop-titlebar-controls {
  display: flex;
  flex-shrink: 0;
}
.desktop-titlebar-controls button {
  width: 46px;
  height: 100%;
  min-height: 0;
  padding: 0;
  border: 0;
  border-radius: 0;
  background: transparent;
  cursor: default;
}
.desktop-titlebar-controls button:hover {
  background: var(--selected);
}
.desktop-titlebar-controls .desktop-titlebar-close:hover {
  color: var(--danger);
  background: var(--danger-soft);
}
.desktop-titlebar-controls button:focus-visible {
  outline-offset: calc(-1 * var(--focus-width) - 1px);
}
.desktop-titlebar-controls .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
</style>
