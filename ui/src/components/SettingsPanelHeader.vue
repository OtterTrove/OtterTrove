<script setup lang="ts">
import { ref } from "vue";
import AppIcon from "./AppIcon.vue";

defineProps<{ title: string; icon: string }>();
const heading = ref<HTMLHeadingElement>();
defineExpose({ focus: () => heading.value?.focus() });
</script>

<template>
  <header class="settings-panel-header">
    <span class="settings-panel-icon"><AppIcon :name="icon" /></span>
    <h2 ref="heading" tabindex="-1">{{ title }}</h2>
    <div v-if="$slots.default" class="settings-panel-actions"><slot /></div>
  </header>
</template>
