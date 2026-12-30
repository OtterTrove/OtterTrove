<script setup lang="ts">
import { ref, watch } from "vue";

defineProps<{ id: string; errorId?: string }>();
const value = defineModel<string>({ required: true });
const emit = defineEmits<{ confirm: []; cancel: [] }>();
const initial = value.value.split("-");
const precision = ref(Math.min(initial.length, 3));
const year = ref(initial[0] ?? "");
const month = ref(initial[1] ?? "");
const day = ref(initial[2] ?? "");
const input = ref<HTMLInputElement>();

watch([precision, year, month, day], () => {
  value.value = [year.value, month.value, day.value]
    .slice(0, precision.value)
    .map((part) => part.trim())
    .join("-");
});

function keys(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
    event.preventDefault();
    emit("confirm");
  } else if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    emit("cancel");
  }
}

defineExpose({
  focus: () => input.value?.focus(),
  select: () => input.value?.select(),
});
</script>

<template>
  <div class="date-filter" @keydown="keys">
    <select v-model.number="precision" aria-label="发行日期精度">
      <option :value="1">按年</option>
      <option :value="2">按月</option>
      <option :value="3">按日</option>
    </select>
    <div class="date-parts">
      <input
        :id="id"
        ref="input"
        v-model="year"
        inputmode="numeric"
        maxlength="4"
        placeholder="年"
        aria-label="发行日期年份"
        :aria-invalid="!!errorId"
        :aria-describedby="errorId"
      />
      <input
        v-if="precision >= 2"
        v-model="month"
        inputmode="numeric"
        maxlength="2"
        placeholder="月"
        aria-label="发行日期月份"
        :aria-invalid="!!errorId"
        :aria-describedby="errorId"
      />
      <input
        v-if="precision === 3"
        v-model="day"
        inputmode="numeric"
        maxlength="2"
        placeholder="日"
        aria-label="发行日期日"
        :aria-invalid="!!errorId"
        :aria-describedby="errorId"
      />
    </div>
  </div>
</template>

<style scoped>
.date-filter {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  padding: var(--space-2);
}
.date-parts {
  display: flex;
  flex: 1 1 9rem;
  gap: var(--space-2);
  min-width: 0;
}
.date-filter input {
  flex: 1;
  min-width: 0;
  width: 3rem;
  padding-inline: var(--space-2);
}
.date-filter select {
  padding-inline: var(--space-2);
}
@container filter (max-width: 480px) {
  .date-filter {
    padding: 0;
    gap: var(--space-3);
  }
  .date-filter input:first-child {
    flex: 1.6;
  }
}
</style>
