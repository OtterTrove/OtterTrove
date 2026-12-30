<script setup lang="ts">
import { useId } from "vue";
import type { PosterBlur } from "../preferences";

const mode = defineModel<PosterBlur>({ required: true });
const id = useId();
const options = [
  { value: "all", text: "全部", label: "全部打码" },
  { value: "restricted", text: "仅成人", label: "仅成人影片打码" },
  { value: "none", text: "不打码", label: "全部不打码" },
] as const;
</script>

<template>
  <div class="poster-blur-control">
    <span :id="`${id}-label`" class="poster-blur-label">海报打码</span>
    <div
      class="film-track"
      role="radiogroup"
      :aria-labelledby="`${id}-label`"
      :data-mode="mode"
    >
      <span class="film-selection" aria-hidden="true" />
      <label
        v-for="option in options"
        :key="option.value"
        class="film-stop"
        :data-mode="option.value"
        :title="option.label"
      >
        <input
          v-model="mode"
          type="radio"
          :name="id"
          :value="option.value"
          :aria-label="option.label"
        />
        <span class="film-frame" aria-hidden="true" />
        <span>{{ option.text }}</span>
      </label>
    </div>
  </div>
</template>

<style scoped>
.poster-blur-control {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  min-inline-size: 0;
}
.poster-blur-label {
  color: var(--text);
  font-size: var(--text-xs);
  white-space: nowrap;
}
.film-track {
  --track-inset: 3px;
  --rail-inset: 5px;
  --perforations: repeating-linear-gradient(
    90deg,
    color-mix(in srgb, var(--muted) 45%, transparent) 0 3px,
    transparent 3px 8px
  );
  position: relative;
  isolation: isolate;
  display: inline-grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  min-block-size: var(--control-h);
  padding-inline: var(--track-inset);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background:
    var(--perforations) center top 2px / calc(100% - 22px) 1px no-repeat,
    var(--perforations) center bottom 2px / calc(100% - 22px) 1px no-repeat,
    var(--subtle);
}
.film-track[data-mode="restricted"] {
  --selection-offset: 100%;
}
.film-track[data-mode="none"] {
  --selection-offset: 200%;
}
.film-selection {
  position: absolute;
  inset-block: var(--rail-inset);
  inset-inline-start: var(--track-inset);
  inline-size: calc((100% - 2 * var(--track-inset)) / 3);
  border: 1px solid var(--selected-border);
  border-radius: 5px;
  background: var(--selected);
  transform: translateX(var(--selection-offset, 0%));
  transition: transform var(--duration-normal) var(--ease-out);
  pointer-events: none;
}
.film-selection::after {
  content: "";
  position: absolute;
  inset: -3px 0 auto;
  margin-inline: auto;
  inline-size: 12px;
  block-size: 2px;
  border-radius: 1px;
  background: var(--primary);
}
.film-stop {
  position: relative;
  display: flex;
  flex-direction: row;
  align-items: center;
  justify-content: center;
  gap: 5px;
  padding-inline: 7px;
  border-radius: 5px;
  color: var(--muted);
  font-size: var(--text-xs);
  line-height: var(--leading-xs);
  white-space: nowrap;
  cursor: pointer;
}
.film-stop input {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  min-height: 0;
  margin: 0;
  opacity: 0;
  cursor: inherit;
}
.film-stop:hover {
  color: var(--text);
}
.film-stop:has(:checked) {
  color: var(--foreground-link);
  font-weight: var(--weight-semibold);
}
.film-stop:has(:focus-visible) {
  z-index: 1;
  outline: var(--focus-width) solid var(--ring);
  outline-offset: var(--focus-offset);
}
.film-frame {
  --frame-scene:
    radial-gradient(circle at 70% 25%, currentColor 1px, transparent 1.25px),
    linear-gradient(135deg, transparent 47%, currentColor 53%) bottom left / 55%
      56% no-repeat,
    linear-gradient(225deg, transparent 47%, currentColor 53%) bottom right /
      55% 56% no-repeat;
  position: relative;
  overflow: hidden;
  flex: none;
  width: 14px;
  height: 15px;
  border: 1px solid currentColor;
  border-radius: 3px;
  transition: transform var(--duration-fast) var(--ease-standard);
}
.film-frame::before,
.film-stop[data-mode="restricted"] .film-frame::after {
  content: "";
  position: absolute;
  inset: 1px;
  background: var(--frame-scene);
}
.film-stop[data-mode="all"] .film-frame::before,
.film-stop[data-mode="restricted"] .film-frame::before {
  filter: blur(1.25px);
}
.film-stop[data-mode="restricted"] .film-frame::after {
  clip-path: inset(0 0 0 50%);
  background-color: var(--subtle);
}
.film-stop[data-mode="restricted"]:has(:checked) .film-frame::after {
  background-color: var(--selected);
}
@media (pointer: coarse) {
  .film-track {
    min-block-size: calc(var(--touch-h) + 2px);
  }
}
@media (prefers-reduced-motion: no-preference) {
  .film-stop:active .film-frame {
    transform: scale(0.87);
  }
}
@media (forced-colors: active) {
  .film-selection {
    border: 2px solid Highlight;
  }
  .film-stop:has(:focus-visible) {
    outline-color: Highlight;
  }
}
</style>
