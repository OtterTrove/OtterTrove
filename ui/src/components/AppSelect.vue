<script setup lang="ts" generic="T extends string | number">
import { computed } from "vue";
import {
  SelectRoot,
  SelectTrigger,
  SelectPortal,
  SelectContent,
  SelectViewport,
  SelectItem,
  SelectItemText,
  SelectItemIndicator,
} from "reka-ui";
import AppIcon from "./AppIcon.vue";
defineOptions({ inheritAttrs: false });
const props = defineProps<{
  modelValue?: T | null;
  options: readonly { value: T; label: string }[];
  label: string;
}>();
const emit = defineEmits<{ "update:modelValue": [value: T] }>();
// Reka reserves the empty string for clearing. Encode every key, including “全部”.
const keyOf = (value: T) => typeof value + ":" + value;
const chosen = computed(() =>
  props.options.find((o) => o.value === props.modelValue),
);
function select(key: unknown) {
  const option = props.options.find((o) => keyOf(o.value) === key);
  if (option) emit("update:modelValue", option.value);
}
</script>
<template>
  <SelectRoot
    :model-value="chosen ? keyOf(chosen.value) : ''"
    @update:model-value="select"
  >
    <SelectTrigger
      v-bind="$attrs"
      type="button"
      class="app-select"
      :aria-label="label"
    >
      <span>{{ chosen?.label || "请选择" }}</span
      ><AppIcon name="chevron-down" />
    </SelectTrigger>
    <SelectPortal
      ><SelectContent
        class="app-select-menu"
        position="popper"
        align="start"
        :side-offset="4"
        :collision-padding="8"
        :body-lock="false"
        :aria-label="label"
      >
        <SelectViewport
          ><SelectItem
            v-for="option in options"
            :key="keyOf(option.value)"
            :value="keyOf(option.value)"
            :text-value="option.label"
            class="app-select-option"
          >
            <SelectItemText>{{ option.label }}</SelectItemText
            ><SelectItemIndicator
              ><AppIcon name="check"
            /></SelectItemIndicator> </SelectItem
        ></SelectViewport> </SelectContent
    ></SelectPortal>
  </SelectRoot>
</template>
