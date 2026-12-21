<script setup lang="ts">
import logo from "./logo.svg";
defineProps<{ ok?: boolean; paused?: boolean }>();
</script>
<template>
  <svg class="wu-art" viewBox="0 0 110 96" fill="none" aria-hidden="true">
    <rect
      x="7"
      y="12"
      width="87"
      height="60"
      rx="8"
      fill="#eee9fa"
      stroke="#46365f"
      stroke-width="3"
    />
    <path
      d="M43 72l-3 10H29m29-10 3 10h10M29 82h42"
      stroke="#46365f"
      stroke-width="3"
      stroke-linecap="round"
    />
    <image :href="logo" x="31" y="24" width="38" height="36" />
    <circle
      cx="87"
      cy="65"
      r="18"
      :fill="paused ? '#6c4dbc' : ok ? '#218564' : '#b96b16'"
      stroke="white"
      stroke-width="3"
    />
    <path
      :d="
        paused
          ? 'M83 59v12m8-12v12'
          : ok
            ? 'M79 65l5 5 10-11'
            : 'M87 57v9m0 6v.2'
      "
      stroke="white"
      stroke-width="3.5"
      stroke-linecap="round"
    />
  </svg>
</template>
