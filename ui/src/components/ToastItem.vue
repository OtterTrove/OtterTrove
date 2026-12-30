<script setup lang="ts">
import { computed, ref, watch, onUnmounted } from "vue";
import type { Tone } from "../toast";
import AppIcon from "./AppIcon.vue";
const props = defineProps<{
  text: string;
  tone: Tone;
  revision: number;
  inactive: boolean;
}>();
const emit = defineEmits<{ dismiss: [] }>();
const hover = ref(false),
  focus = ref(false);
const paused = computed(() => props.inactive || hover.value || focus.value);
const duration = () =>
  props.tone === "warning" || props.tone === "error" ? 8000 : 5000;
let remaining = duration(),
  started = 0,
  timer: ReturnType<typeof setTimeout> | undefined;
function stop() {
  if (timer === undefined) return;
  clearTimeout(timer);
  timer = undefined;
  remaining = Math.max(0, remaining - (performance.now() - started));
}
watch(
  [paused, () => props.revision],
  ([hold, rev], old) => {
    stop();
    if (old && rev !== old[1]) remaining = duration();
    if (!hold) {
      started = performance.now();
      timer = setTimeout(() => emit("dismiss"), remaining);
    }
  },
  { immediate: true },
);
onUnmounted(stop);
const labels = {
  success: "成功",
  info: "提示",
  warning: "注意",
  error: "错误",
};
</script>
<template>
  <div
    class="toast-item"
    :data-tone="tone"
    @mouseenter="hover = true"
    @mouseleave="hover = false"
    @focusin="focus = true"
    @focusout="focus = false"
  >
    <AppIcon
      :name="
        tone === 'success' ? 'check' : tone === 'info' ? 'clock' : 'warning'
      "
    />
    <span class="toast-text"
      ><strong>{{ labels[tone] }}</strong
      >{{ text }}</span
    >
    <button
      type="button"
      class="icon-button"
      :aria-label="'关闭通知：' + text"
      @click="emit('dismiss')"
    >
      <AppIcon name="close" />
    </button>
  </div>
</template>
<style>
.toast-item {
  pointer-events: auto;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--space-3);
  padding: var(--space-3) var(--space-4);
  border: 1px solid var(--border);
  border-inline-start: 3px solid var(--accent);
  background: var(--surface);
  color: var(--text);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow-popover);
  --accent: var(--foreground-link);
}
.toast-item[data-tone="error"] {
  --accent: var(--danger);
}
.toast-item[data-tone="success"] {
  --accent: var(--success);
}
.toast-item[data-tone="warning"] {
  --accent: var(--warning);
}
.toast-item > .app-icon {
  color: var(--accent);
  margin-top: var(--space-2);
}
.toast-text {
  max-height: min(12rem, 18dvh);
  overflow-y: auto;
  overflow-wrap: anywhere;
  font-size: var(--text-sm);
  line-height: var(--leading-sm);
}
.toast-text strong {
  display: block;
  color: var(--accent);
  font-size: var(--text-xs);
}
@media (prefers-reduced-motion: no-preference) {
  .toast-item {
    animation: toast-in var(--duration-normal) ease-out;
  }
  @keyframes toast-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }
}
</style>
