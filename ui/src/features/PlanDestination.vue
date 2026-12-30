<script setup lang="ts">
import type { Destination, RuleField } from "../api";
import { displayPath } from "../domain";

defineProps<{ destination: Destination }>();
const names: Record<RuleField, string> = {
  tag: "标签",
  genre: "类别",
  actor: "演员",
  year: "发行年份",
  publisher: "发行商",
  producer: "片商",
  series: "系列",
};
</script>

<template>
  <dl class="summary-list destination-summary">
    <dt>{{ destination.rule_name ? "命中规则" : "默认媒体库" }}</dt>
    <dd>
      {{
        destination.rule_name
          ? [destination.priority, destination.rule_name].join(" · ")
          : destination.library_name
      }}
    </dd>
    <template v-if="destination.matched.length">
      <dt>匹配条件</dt>
      <dd>
        {{
          destination.matched
            .map((item) => names[item.field] + "「" + item.value + "」")
            .join("、")
        }}
      </dd>
    </template>
    <dt>输出目录</dt>
    <dd class="path">{{ displayPath(destination.root) }}</dd>
    <dt>影片目录</dt>
    <dd class="path">{{ displayPath(destination.directory) }}</dd>
  </dl>
</template>

<style scoped>
.destination-summary dd {
  overflow-wrap: anywhere;
}
</style>
