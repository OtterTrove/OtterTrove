<script setup lang="ts">
import { computed, nextTick } from "vue";
import { usePreferences } from "../preferences";
import AppIcon from "./AppIcon.vue";
const preferences = usePreferences();
const dark = computed(() => preferences.effectiveTheme === "dark");
const label = computed(() =>
  dark.value ? "切换到浅色模式" : "切换到深色模式",
);
// Adapted from discord-quest-helper. See public/discord-quest-helper-LICENSE.txt.
function toggleTheme(event: MouseEvent) {
  const root = document.documentElement;
  if (root.classList.contains("theme-view-transition")) return;
  if (
    !document.startViewTransition ||
    matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    preferences.toggleTheme();
    return;
  }
  const rect = (
    event.currentTarget as HTMLButtonElement
  ).getBoundingClientRect();
  const x = event.detail ? event.clientX : rect.left + rect.width / 2;
  const y = event.detail ? event.clientY : rect.top + rect.height / 2;
  const radius = Math.hypot(
    Math.max(x, innerWidth - x),
    Math.max(y, innerHeight - y),
  );
  root.style.setProperty("--theme-transition-x", x + "px");
  root.style.setProperty("--theme-transition-y", y + "px");
  root.classList.add("theme-view-transition");
  let ripple: Animation | undefined;
  const cleanup = () => {
    ripple?.cancel();
    root.classList.remove("theme-view-transition");
    root.style.removeProperty("--theme-transition-x");
    root.style.removeProperty("--theme-transition-y");
  };
  try {
    const transition = document.startViewTransition(async () => {
      preferences.toggleTheme();
      await nextTick();
    });
    void transition.ready
      .then(() => {
        ripple = root.animate(
          {
            clipPath: [
              `circle(0px at ${x}px ${y}px)`,
              `circle(${radius}px at ${x}px ${y}px)`,
            ],
          },
          {
            duration: 500,
            easing: "ease-out",
            fill: "both",
            pseudoElement: "::view-transition-new(root)",
          },
        );
      })
      .catch(() => transition.skipTransition());
    void transition.finished.then(cleanup, cleanup);
  } catch {
    cleanup();
    preferences.toggleTheme();
  }
}
</script>
<template>
  <button
    type="button"
    class="icon-button theme-toggle"
    :aria-label="label"
    :title="label"
    @click="toggleTheme"
  >
    <AppIcon :name="dark ? 'sun' : 'moon'" />
  </button>
</template>
