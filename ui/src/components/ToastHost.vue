<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { useToast } from "../toast";
import ToastItem from "./ToastItem.vue";
defineProps<{ covered: boolean }>();
const { visible, dismiss } = useToast();
const inactive = ref(true);
function sync() {
  inactive.value = document.hidden || !document.hasFocus();
}
onMounted(() => {
  sync();
  document.addEventListener("visibilitychange", sync);
  window.addEventListener("focus", sync);
  window.addEventListener("blur", sync);
});
onUnmounted(() => {
  document.removeEventListener("visibilitychange", sync);
  window.removeEventListener("focus", sync);
  window.removeEventListener("blur", sync);
});
</script>
<template>
  <Teleport to="body">
    <aside v-show="!covered" class="toast-host" aria-label="操作通知">
      <ToastItem
        v-for="item in visible"
        :key="item.id"
        v-bind="item"
        :inactive="inactive || covered"
        @dismiss="dismiss(item.id)"
      />
    </aside>
    <div
      v-for="urgent in [false, true]"
      :key="String(urgent)"
      class="toast-announcer"
      :aria-live="urgent ? 'assertive' : 'polite'"
      aria-relevant="additions"
    >
      <div
        v-for="item in visible.filter((n) => (n.tone === 'error') === urgent)"
        :key="item.id"
      >
        {{ item.text }}
      </div>
    </div>
  </Teleport>
</template>
<style>
.toast-host {
  position: fixed;
  z-index: var(--z-toast);
  top: calc(
    env(safe-area-inset-top, 0px) + var(--desktop-titlebar-h) + var(--header-h) +
      var(--space-4)
  );
  right: max(var(--space-5), env(safe-area-inset-right));
  width: min(24rem, calc(100% - 2rem));
  display: grid;
  gap: var(--space-3);
  pointer-events: none;
}
.toast-announcer {
  position: absolute;
  width: 1px;
  height: 1px;
  clip-path: inset(50%);
  overflow: hidden;
  white-space: nowrap;
}
@media (max-width: 600px) {
  .toast-host {
    right: max(var(--space-4), env(safe-area-inset-right));
    left: max(var(--space-4), env(safe-area-inset-left));
    width: auto;
  }
}
</style>
