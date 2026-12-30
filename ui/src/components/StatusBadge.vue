<script setup lang="ts">
import { computed } from "vue";
import { label } from "../api";
import AppIcon from "./AppIcon.vue";
const props = defineProps<{ status: string; caption?: string }>();
const tone = computed(() =>
  ["succeeded", "completed", "ok", "organized", "in_library", "scraped"].includes(props.status)
    ? "success"
    : [
          "failed",
          "parse_error",
          "client_upgrade_required",
          "dependency_unavailable",
          "worker_error",
        ].includes(props.status)
      ? "danger"
      : [
            "needs_attention",
            "needs_review",
            "partially_completed",
            "completed_with_warnings",
            "blocked",
            "geoblocked",
            "challenge_required",
            "authentication_required",
            "network_error",
            "deadline_exceeded",
            "rate_limited",
            "circuit_open",
          ].includes(props.status)
        ? "warning"
        : ["running", "executing", "confirmed", "review", "scraping"].includes(props.status)
          ? "info"
          : "neutral",
);
</script>
<template>
  <span :class="['status-badge', tone]"
    ><AppIcon v-if="tone === 'success'" name="check" /><AppIcon
      v-else-if="tone === 'warning' || tone === 'danger'"
      name="warning"
    /><span v-else class="badge-dot" />{{ caption || label(status) }}</span
  >
</template>
