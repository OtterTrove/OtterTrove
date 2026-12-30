<script setup lang="ts">
import AppIcon from "../components/AppIcon.vue";
import type {
  FilterDisplayPart,
  FilterGroup,
  FilterPart,
} from "./libraryFilterExpression";

defineProps<{
  parts: FilterDisplayPart[];
  controls: {
    disabled: boolean;
    selected(group: FilterGroup): boolean;
    drop(group: FilterGroup): boolean;
    dragging(group: FilterGroup): boolean;
    select(group: FilterGroup, event: MouseEvent): void;
    press(group: FilterGroup, event: PointerEvent): void;
    remove(group: FilterGroup): void;
    keys(group: FilterGroup, event: KeyboardEvent): void;
  };
}>();
defineSlots<{ default(props: { part: FilterPart }): unknown }>();
</script>

<template>
  <template v-for="part in parts" :key="part.start">
    <div
      v-if="part.kind === 'group'"
      class="expression-group"
      role="group"
      aria-label="括号分组"
      :class="{
        'group-selected': controls.selected(part),
        'group-drop': controls.drop(part),
        'group-dragging': controls.dragging(part),
      }"
      :data-operand-start="part.start"
      :data-group-start="part.start"
      @click.self="controls.select(part, $event)"
      @pointerdown.self="controls.press(part, $event)"
    >
      <button
        type="button"
        class="group-handle"
        aria-label="选择括号分组"
        :disabled="controls.disabled"
        :aria-pressed="controls.selected(part)"
        aria-keyshortcuts="Alt+ArrowLeft Alt+ArrowRight"
        @click="controls.select(part, $event)"
        @pointerdown="controls.press(part, $event)"
        @keydown="controls.keys(part, $event)"
      >
        {{ part.open }}
      </button>
      <div
        class="group-parts"
        @click.self="controls.select(part, $event)"
        @pointerdown.self="controls.press(part, $event)"
      >
        <LibraryFilterGroup :parts="part.parts" :controls="controls">
          <template #default="{ part: member }">
            <slot :part="member" />
          </template>
        </LibraryFilterGroup>
      </div>
      <span
        aria-hidden="true"
        class="group-bracket"
        @click="controls.select(part, $event)"
        @pointerdown="controls.press(part, $event)"
        >{{ part.close }}</span
      >
      <button
        type="button"
        class="group-remove"
        aria-label="删除括号分组"
        :disabled="controls.disabled"
        @click="controls.remove(part)"
      >
        <AppIcon name="close" />
      </button>
    </div>
    <slot v-else :part="part" />
  </template>
</template>

<style scoped>
.expression-group {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  max-width: 100%;
  padding: var(--space-1) var(--space-2);
  border: 1px solid var(--control-border);
  border-radius: var(--radius-md);
  background: var(--surface);
}
.expression-group.group-selected,
.expression-group.group-drop {
  border-color: var(--foreground-link);
}
.expression-group.group-drop {
  box-shadow: 0 0 0 1px var(--foreground-link);
}
.expression-group.group-dragging {
  opacity: 0.55;
}
.group-parts {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2) var(--space-3);
  min-width: 0;
}
.group-bracket {
  flex: none;
  color: var(--muted);
}
.group-handle,
.group-remove {
  flex: none;
  min-height: var(--control-h);
  padding-inline: var(--space-2);
  border-color: transparent;
  background: transparent;
  color: var(--muted);
}
.group-handle {
  cursor: grab;
  touch-action: none;
}
.group-handle[aria-pressed="true"] {
  background: var(--selected);
  color: var(--foreground-link);
}
.group-remove:hover:enabled {
  background: var(--danger-soft);
  color: var(--danger);
}
@container filter (max-width: 480px) {
  .group-parts {
    gap: var(--space-2);
  }
  .expression-group {
    padding: var(--space-2);
    gap: var(--space-1);
  }
  .group-handle,
  .group-remove {
    padding-inline: var(--space-1);
  }
}
</style>
