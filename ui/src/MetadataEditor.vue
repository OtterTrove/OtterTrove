<script setup lang="ts">
import AppSelect from "./components/AppSelect.vue";
import { computed, ref, watch } from "vue";
import type { Metadata } from "./api";
import { fieldLabels, fieldGroups } from "./domain";
import AppIcon from "./components/AppIcon.vue";
const props = defineProps<{
  values: Metadata;
  locked: Metadata;
  disabled?: boolean;
  changed?: string[];
}>();
const emit = defineEmits<{
  edit: [field: string, value: unknown];
  unlock: [field: string];
  focus: [field: string];
  invalid: [value: boolean];
}>();
const arrays = new Set([
  "actress",
  "genre",
  "genre_id",
  "genre_norm",
  "output_tags",
  "preview_pics",
  "magnet",
]);
const photos = ref<{ name: string; url: string }[]>([]),
  photoError = ref("");
const photoMap = computed(() =>
  Object.fromEntries(
    photos.value
      .filter((p) => p.name.trim())
      .map((p) => [p.name.trim(), p.url.trim()]),
  ),
);
watch(
  () => props.values.actress_pics,
  (value) => {
    const next = value && typeof value === "object" ? value : {};
    if (JSON.stringify(next) !== JSON.stringify(photoMap.value))
      photos.value = Object.entries(next as Record<string, string>).map(
        ([name, url]) => ({ name, url }),
      );
  },
  { immediate: true },
);
function display(key: string) {
  const value = props.values[key];
  return Array.isArray(value)
    ? value.join("\n")
    : value == null
      ? ""
      : String(value);
}
function input(key: string, event: Event) {
  const value = (event.target as HTMLInputElement).value;
  emit(
    "edit",
    key,
    arrays.has(key)
      ? value
          .split(
            key === "magnet" || key === "preview_pics" ? /\n/ : /[\n、,，]/,
          )
          .map((s) => s.trim())
          .filter(Boolean)
      : value,
  );
}
function clear(key: string) {
  emit(
    "edit",
    key,
    arrays.has(key)
      ? []
      : key === "actress_pics"
        ? {}
        : key === "uncensored"
          ? null
          : "",
  );
  if (key === "actress_pics") {
    photos.value = [];
    photoError.value = "";
    emit("invalid", false);
  }
}
function photoInput() {
  const names = photos.value.map((p) => p.name.trim()).filter(Boolean);
  photoError.value =
    new Set(names).size === names.length ? "" : "演员姓名不能重复";
  emit("invalid", !!photoError.value);
  if (!photoError.value) emit("edit", "actress_pics", photoMap.value);
}
</script>
<template>
  <div class="metadata-editor">
    <details
      v-for="(group, index) in fieldGroups"
      :key="group.id"
      :open="index < 2"
      class="field-group"
    >
      <summary>
        {{ group.title }}
        <span class="muted small">{{ group.fields.length }} 项</span>
      </summary>
      <div class="field-group-content">
        <fieldset
          v-for="key in group.fields"
          :key="key"
          :disabled="disabled"
          class="metadata-field"
          @focusin="emit('focus', key)"
        >
          <div class="field-heading">
            <label :for="`metadata-${key}`">{{ fieldLabels[key] }}</label
            ><span
              :class="[
                'field-origin',
                { 'is-changed': changed?.includes(key) },
              ]"
              ><AppIcon v-if="key in locked" name="lock" />{{
                changed?.includes(key)
                  ? "未保存"
                  : key in locked
                    ? "人工锁定"
                    : "来源值"
              }}</span
            >
          </div>
          <AppSelect
            v-if="key === 'uncensored'"
            :id="`metadata-${key}`"
            :model-value="
              values[key] === true
                ? 'true'
                : values[key] === false
                  ? 'false'
                  : 'null'
            "
            @update:model-value="
              emit(
                'edit',
                key,
                String($event) === 'null' ? null : String($event) === 'true',
              )
            "
            :label="fieldLabels[key]"
            :options="[
              { value: 'null', label: '未指定' },
              { value: 'false', label: '有码' },
              { value: 'true', label: '无码' },
            ]"
          />
          <div v-else-if="key === 'actress_pics'" class="actor-photo-editor">
            <div
              v-for="(photo, index) in photos"
              :key="index"
              class="photo-row"
            >
              <input
                v-model="photo.name"
                :aria-label="`演员姓名 ${index + 1}`"
                placeholder="姓名"
                @input="photoInput"
              /><input
                v-model="photo.url"
                :aria-label="`演员头像地址 ${index + 1}`"
                placeholder="https://…"
                @input="photoInput"
              /><button
                type="button"
                class="text-action"
                :aria-label="`移除演员头像 ${index + 1}`"
                @click="
                  photos.splice(index, 1);
                  photoInput();
                "
              >
                移除
              </button>
            </div>
            <p v-if="photoError" class="text-danger" role="alert">
              {{ photoError }}
            </p>
            <button
              type="button"
              class="text-action"
              @click="photos.push({ name: '', url: '' })"
            >
              添加演员头像
            </button>
          </div>
          <textarea
            v-else-if="arrays.has(key) || key === 'plot'"
            :id="`metadata-${key}`"
            :value="display(key)"
            :rows="key === 'plot' ? 5 : 2"
            :placeholder="arrays.has(key) ? '每行一项' : ''"
            @input="input(key, $event)"
          /><input
            v-else
            :id="`metadata-${key}`"
            :type="key === 'publish_date' ? 'text' : 'text'"
            :inputmode="
              ['score', 'duration'].includes(key) ? 'decimal' : undefined
            "
            :value="display(key)"
            @input="input(key, $event)"
          />
          <div class="field-actions" v-if="key in locked || (key === 'actress_pics' ? photos.length : display(key))">
            <button type="button" class="text-action" :aria-label="'清空' + fieldLabels[key]" @click="clear(key)">
              清空</button
            ><button
              v-if="key in locked"
              type="button"
              class="text-action"
              :aria-label="'解除' + fieldLabels[key] + '的人工锁定'"
              @click="emit('unlock', key)"
            >
              解除人工锁定
            </button>
          </div>
        </fieldset>
      </div>
    </details>
  </div>
</template>
