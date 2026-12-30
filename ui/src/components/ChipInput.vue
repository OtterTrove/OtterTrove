<script setup lang="ts">
import { useId, ref, nextTick } from "vue";
import AppIcon from "./AppIcon.vue";
const props = defineProps<{
  label: string;
  items: string[];
  editing?: number;
  help?: string;
  error?: string;
}>();
const draft = defineModel<string>("draft", { required: true });
const emit = defineEmits<{
  blur: [];
  commit: [];
  cancel: [];
  edit: [index: number];
  remove: [index: number];
}>();
const id = useId(),
  input = ref<HTMLInputElement>();
function enter(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  emit("commit");
}
async function edit(index: number) {
  emit("edit", index);
  await nextTick();
  input.value?.focus();
  input.value?.select();
}
function remove(index: number) {
  emit("remove", index);
  input.value?.focus();
}
</script>
<template>
  <div class="chip-field">
    <label :for="id">{{ props.label }}</label>
    <div class="chip-box" @click.self="input?.focus()">
      <span
        class="entry-chip"
        v-for="(item, index) in items"
        :key="index"
        :class="{ editing: editing === index }"
      >
        <button
          type="button"
          class="chip-text"
          :aria-label="'编辑 ' + item"
          @click="edit(index)"
        >
          {{ item }}</button
        ><button
          type="button"
          :aria-label="'移除 ' + item"
          @click="remove(index)"
        >
          <AppIcon name="close" />
        </button>
      </span>
      <input
        :id="id"
        ref="input"
        v-model="draft"
        :aria-invalid="!!error"
        :aria-describedby="
          [help && id + '-help', error && id + '-error']
            .filter(Boolean)
            .join(' ') || undefined
        "
        placeholder="输入后按回车"
        spellcheck="false"
        autocomplete="off"
        @blur="emit('blur')"
        @keydown.enter="enter"
        @keydown.esc="!$event.isComposing && emit('cancel')"
      />
    </div>
    <small v-if="help" :id="id + '-help'" class="muted">{{ help }}</small>
    <small v-if="error" :id="id + '-error'" class="text-danger" role="alert">{{
      error
    }}</small>
  </div>
</template>
