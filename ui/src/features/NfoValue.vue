<script setup lang="ts">
import { ref, useId, onUnmounted } from "vue";
import { request } from "../api";
defineOptions({ inheritAttrs: false });
const props = defineProps<{ field: string }>();
const value = defineModel<string>({ required: true });
const items = ref<string[]>([]);
const id = useId();
let timer: ReturnType<typeof setTimeout>;
let controller: AbortController | undefined;
function suggest() {
  clearTimeout(timer);
  controller?.abort();
  timer = setTimeout(async () => {
    const fields = props.field === "both" ? ["tag", "genre"] : [props.field];
    const abort = new AbortController();
    controller = abort;
    const values = await Promise.all(
      fields.map((field) =>
        request<string[]>(
          "/library-filter-values?" +
            new URLSearchParams({ field, q: value.value }),
          { signal: abort.signal },
        ).catch(() => []),
      ),
    );
    if (!abort.signal.aborted) items.value = [...new Set(values.flat())];
  }, 180);
}
onUnmounted(() => {
  clearTimeout(timer);
  controller?.abort();
});
</script>
<template>
  <input
    v-bind="$attrs"
    v-model="value"
    :list="id"
    autocomplete="off"
    @input="suggest"
    @focus="suggest"
  />
  <datalist :id="id">
    <option v-for="item in items" :key="item" :value="item" />
  </datalist>
</template>
