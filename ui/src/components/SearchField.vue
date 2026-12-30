<script setup lang="ts">
import { ref } from "vue";
import AppIcon from "./AppIcon.vue";

defineProps<{ label: string; placeholder?: string; maxlength?: number }>();
const value = defineModel<string>({ required: true });
const input = ref<HTMLInputElement>();
function clear() {
  value.value = "";
  input.value?.focus();
}
</script>
<template>
  <div class="search-field">
    <AppIcon name="search" />
    <input
      ref="input"
      v-model="value"
      :aria-label="label"
      :placeholder="placeholder || label"
      :maxlength="maxlength"
      @keydown.esc="!$event.isComposing && clear()"
    />
    <button
      v-if="value"
      type="button"
      class="icon-button clear-search"
      :aria-label="'清空' + label"
      @click="clear"
    >
      <AppIcon name="close" />
    </button>
  </div>
</template>
