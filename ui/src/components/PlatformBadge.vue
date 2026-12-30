<script setup lang="ts">
import plex from "../assets/platforms/plex.svg";
import jellyfin from "../assets/platforms/jellyfin.svg";
import emby from "../assets/platforms/emby.svg";
import kodi from "../assets/platforms/kodi.svg";

const logos = { Plex: plex, Jellyfin: jellyfin, Emby: emby, Kodi: kodi };
defineProps<{ platform: keyof typeof logos }>();
</script>

<template>
  <span class="platform-badge">
    <img :src="logos[platform]" alt="" width="14" height="14" />
    {{ platform }}
  </span>
</template>

<style scoped>
.platform-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 6px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--subtle);
  color: var(--text);
  font-size: var(--text-xs);
  line-height: var(--leading-xs);
  font-weight: var(--weight-medium);
  white-space: nowrap;
  user-select: none;
}
</style>
