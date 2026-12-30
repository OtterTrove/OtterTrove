<script setup lang="ts">
defineProps<{ name: string }>();
const paths: Record<string, string> = {
  plug: "m14 5 3-3m2 8 3-3M9 8l7 7m-5-5-4 4a4 4 0 0 0 5 5l4-4M5 22l3-3M9 8l3-3 7 7-3 3",
  copy: "M8 8h12v13H8zM4 16V3h11",
  workbench: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  media: "M3 6h7l2 2h9v12H3zM3 6V3h6l2 2",
  jobs: "M4 6h3m4 0h9M4 12h3m4 0h9M4 18h3m4 0h9",
  playground: "M9 3h6m-5 0v6l-6 10a1.3 1.3 0 0 0 1 2h14a1.3 1.3 0 0 0 1-2L14 9V3M7 15h10",
  sources:
    "M12 7v5M5 17v-5h14v5M10 5a2 2 0 1 0 4 0 2 2 0 0 0-4 0M3 19a2 2 0 1 0 4 0 2 2 0 0 0-4 0M17 19a2 2 0 1 0 4 0 2 2 0 0 0-4 0",
  settings:
    "M4 6h3m4 0h9M4 12h9m4 0h3M4 18h5m4 0h7M7 4h4v4H7zM13 10h4v4h-4zM9 16h4v4H9z",
  filter: "M3 5h18l-7 8v6l-4 2v-8z",
  library: "M3 4h4v16H3zM10 4h3v16h-3zM16 5l3-1 3 15-3 1z",
  play: "M6 4v16l13-8z",
  undo: "M9 4 4 9l5 5M4 9h10a6 6 0 0 1 0 12h-3",
  "chevron-right": "m9 6 6 6-6 6",
  translate: "M3 5h12M9 3v2m4 0C12 12 8 15 3 17M5 9c1 2 3 4 6 6m1 6 5-13 5 13m-8-4h6",
  archive: "M3 4h18v5H3zM5 9v11h14V9m-9 4h4",
  eye: "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12Zm13 0a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
  "eye-off": "M3 3l18 18M9 5.5 12 5c6 0 10 7 10 7s-1 2-3 4M6 7C3 9 2 12 2 12s4 7 10 7c2 0 3-.3 5-1M10 10a3 3 0 0 0 4 4",
  people: "M15 21v-2a5 5 0 0 0-5-5H7a5 5 0 0 0-5 5v2M8.5 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8M16 4a4 4 0 0 1 0 7m1 3a5 5 0 0 1 5 5v2",
  film: "M3 4h18v16H3zM7 4v16M17 4v16M3 9h4m10 0h4M3 15h4m10 0h4",
  code: "m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16",
  help: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M9.5 9a2.5 2.5 0 1 1 4 2c-1 .7-1.5 1-1.5 2.5M12 17h.01",
  "chevron-down": "m6 9 6 6 6-6",
  arrow: "M4 12h15m-5-5 5 5-5 5",
  back: "M20 12H5m5-5-5 5 5 5",
  check: "m5 12 4 4L19 6",
  warning: "m12 3 10 18H2zM12 9v5m0 3v1",
  clock: "M12 7v5l3 2M3 12a9 9 0 1 0 18 0 9 9 0 0 0-18 0",
  search: "M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14m5 12 6 6",
  close: "m6 6 12 12M6 18 18 6",
  minimize: "M5 12h14",
  maximize: "M5 5h14v14H5z",
  restore: "M8 5V3h13v13h-2M3 8h13v13H3z",
  plus: "M12 4v16M4 12h16",
  refresh: "M21 3v6h-6M21 9l-3-3a8.5 8.5 0 1 0 2 9",
  menu: "M4 6h16M4 12h16M4 18h16",
  lock: "M6 10h12v11H6zM8 10V7a4 4 0 0 1 8 0v3",
  logout: "M9 4H4v16h5M10 12h11m-5-5 5 5-5 5",
  file: "M5 2h9l5 5v15H5zM14 2v6h5",
  grid: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  list: "M3 5h18M3 12h18M3 19h18",
  moon: "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5Z",
  monitor: "M3 4h18v13H3zM12 17v4m-4 0h8",
  collapse: "M3 4h18v16H3zM9 4v16m7-11-3 3 3 3",
  expand: "M3 4h18v16H3zM9 4v16m4-11 3 3-3 3",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1",
};
</script>
<template>
  <svg
    class="app-icon"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.75"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path :d="paths[name] || paths.file" />
  </svg>
</template>
