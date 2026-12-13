<script setup lang="ts">
defineProps<{ name: string }>();
const paths: Record<string, string> = {
  folder: "M3 6h7l2 2h9v12H3z",
  file: "M5 3h9l5 5v13H5z M14 3v6h5 M9 13h6 M9 17h6",
  settings: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8 M9 3h6l1 3 3 1 2 5-2 5-3 1-1 3H9l-1-3-3-1-2-5 2-5 3-1z",
  dashboard: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  task: "M12 3v18 M3 12h18",
  history: "M3 11a9 9 0 1 1 2 7 M3 4v7h7 M12 7v5l3 2",
  more: "M4 12h.01 M12 12h.01 M20 12h.01",
  computer: "M3 4h18v12H3z M8 21h8 M12 16v5",
  terminal: "M3 4h18v16H3z M7 8l3 3-3 3 M13 15h4",
  palette:
    "M12 3a9 9 0 1 0 0 18h1a2 2 0 0 0 1-4 2 2 0 0 1 1-4h3a3 3 0 0 0 3-3c0-4-4-7-9-7 M7 9h.01 M10 6h.01 M15 6h.01 M18 9h.01",
  info: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18 M12 11v6 M12 7h.01",
  back: "M19 12H5 M12 5l-7 7 7 7",
  chevron: "M9 5l7 7-7 7",
  check: "M5 12l4 4L19 6",
  refresh: "M20 7a9 9 0 1 0 1 8 M20 3v5h-5",
  send: "M21 3l-7 18-4-7-7-4z M10 14L21 3",
  stop: "M6 6h12v12H6z",
  agent:
    "M9 3h6 M12 3v3 M5 6h14v14H5z M9 11h.01 M15 11h.01 M9 16h6 M2 10v6 M22 10v6",
  eye: "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  "eye-off":
    "M3 3l18 18 M10.6 10.6a3 3 0 0 0 4.2 4.2 M9.9 5.2A9.8 9.8 0 0 1 12 5c6.5 0 10 7 10 7a17.4 17.4 0 0 1-3.2 4.2 M6.6 6.6A16.7 16.7 0 0 0 2 12s3.5 7 10 7a9.9 9.9 0 0 0 4.4-1",
  scan: "M3 8V5a2 2 0 0 1 2-2h3 M16 3h3a2 2 0 0 1 2 2v3 M21 16v3a2 2 0 0 1-2 2h-3 M8 21H5a2 2 0 0 1-2-2v-3 M3 12h18",
};
</script>
<template>
  <svg
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    <path :d="paths[name] || paths.info!" />
  </svg>
</template>
