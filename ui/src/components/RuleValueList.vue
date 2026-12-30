<script setup lang="ts">
import { computed, ref } from "vue";
import ChipInput from "./ChipInput.vue";
const values = defineModel<string[]>({ required: true });
defineProps<{ label: string }>();
// Keep the visible chips stable while the actual settings draft tracks each edit.
const before = ref<string[]>(),
  editing = ref<number>(),
  text = ref("");
const items = computed(() => before.value ?? values.value);
function update(value: string) {
  before.value ??= [...values.value];
  text.value = value;
  const next = [...before.value];
  next.splice(
    editing.value ?? next.length,
    editing.value === undefined ? 0 : 1,
    ...value
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean),
  );
  values.value = [...new Set(next)];
}
function reset() {
  before.value = undefined;
  editing.value = undefined;
  text.value = "";
}
function edit(index: number) {
  before.value = [...values.value];
  editing.value = index;
  text.value = values.value[index];
}
function cancel() {
  if (before.value) values.value = before.value;
  reset();
}
function remove(index: number) {
  values.value = values.value.filter((_, i) => i !== index);
  reset();
}
function paste(event: ClipboardEvent) {
  const data = event.clipboardData?.getData("text");
  const input = event.target;
  if (!(input instanceof HTMLInputElement) || !data?.includes("\n")) return;
  event.preventDefault();
  update(
    input.value.slice(0, input.selectionStart ?? 0) +
      data +
      input.value.slice(input.selectionEnd ?? input.value.length),
  );
  reset();
}
</script>
<template>
  <ChipInput
    :label="label"
    :items="items"
    :editing="editing"
    :draft="text"
    @update:draft="update"
    @commit="reset"
    @blur="reset"
    @cancel="cancel"
    @edit="edit"
    @remove="remove"
    @paste="paste"
  />
</template>
