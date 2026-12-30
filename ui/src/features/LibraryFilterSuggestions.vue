<script setup lang="ts">
defineProps<{
  id: string;
  field: string;
  values: string[];
  highlighted: number;
}>();
defineEmits<{ choose: [value: string] }>();
</script>

<template>
  <ul
    :id="id"
    class="filter-suggestions"
    role="listbox"
    :aria-label="field + '候选值'"
  >
    <li
      v-for="(value, index) in values"
      :id="id + '-' + index"
      :key="value"
      role="option"
      :aria-selected="highlighted === index"
      @mousedown.prevent
      @click="$emit('choose', value)"
    >
      {{ value }}
    </li>
  </ul>
</template>

<style scoped>
.filter-suggestions {
  position: absolute;
  z-index: 3;
  inset-inline: 0;
  top: calc(100% + var(--space-1));
  max-height: min(16rem, 42dvh);
  margin: 0;
  padding: var(--space-2);
  overflow: auto;
  list-style: none;
  color: var(--text);
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  box-shadow: var(--shadow-popover);
}
.filter-suggestions [role="option"] {
  min-height: var(--control-h);
  padding: var(--space-2) var(--space-3);
  align-content: center;
  overflow-wrap: anywhere;
  border-radius: var(--radius-sm);
  cursor: pointer;
}
.filter-suggestions [aria-selected="true"],
.filter-suggestions [role="option"]:hover {
  color: var(--foreground-link);
  background: var(--selected);
}
</style>
