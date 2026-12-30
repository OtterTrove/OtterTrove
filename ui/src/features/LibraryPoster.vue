<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { requestResponse } from "../api";
import { usePreferences } from "../preferences";
import AppIcon from "../components/AppIcon.vue";

const props = defineProps<{
  id: string;
  available: boolean;
  revision?: number;
  ageRestricted: boolean;
  eager?: boolean;
}>();
const preferences = usePreferences();
const blurred = computed(
  () =>
    preferences.posterBlur === "all" ||
    (preferences.posterBlur === "restricted" && props.ageRestricted === true),
);
const element = ref<HTMLElement>();
const url = ref("");
const visible = ref(false);
let observer: IntersectionObserver | undefined;
function clear() {
  if (url.value) URL.revokeObjectURL(url.value);
  url.value = "";
}
watch(
  [() => props.id, () => props.available, visible, () => props.revision],
  async ([id, available, shown], _, cleanup) => {
    clear();
    if (!available || !shown) return;
    const controller = new AbortController();
    cleanup(() => controller.abort());
    try {
      const response = await requestResponse(`/library-movies/${id}/poster`, {
        signal: controller.signal,
      });
      const blob = await response.blob();
      if (!controller.signal.aborted) url.value = URL.createObjectURL(blob);
    } catch {
      // The same placeholder covers missing, outdated and inaccessible artwork.
    }
  },
);
onMounted(() => {
  if (props.eager || !("IntersectionObserver" in window)) {
    visible.value = true;
    return;
  }
  observer = new IntersectionObserver(
    ([entry]) => {
      if (entry.isIntersecting) {
        visible.value = true;
        observer?.disconnect();
      }
    },
    { rootMargin: "180px" },
  );
  if (element.value) observer.observe(element.value);
});
onUnmounted(() => {
  observer?.disconnect();
  clear();
});
</script>

<template>
  <span ref="element" class="library-poster">
    <img
      v-if="url"
      :src="url"
      :class="{ blurred }"
      alt=""
      decoding="async"
      @error="clear"
    />
    <AppIcon v-else name="media" />
  </span>
</template>

<style scoped>
.library-poster {
  display: grid;
  place-items: center;
  aspect-ratio: 2 / 3;
  overflow: hidden;
  background: var(--surface-raised, var(--canvas));
  border-radius: 8px;
  border: 1px solid var(--border);
  color: var(--muted);
}
.library-poster img {
  display: block;
  width: 100%;
  height: 100%;
  min-height: 0;
  object-fit: cover;
}
.library-poster img.blurred {
  filter: blur(24px);
  transform: scale(1.2);
}
</style>
