<script setup lang="ts">
import { tr } from "./messages";
import { CircleHelp } from "@lucide/vue";
</script>
<template>
  <button
    type="button"
    class="outline ask-icon"
    :title="tr('这是什么')"
    :aria-label="tr('这是什么')"
  >
    <CircleHelp aria-hidden="true" />
  </button>
</template>
<style scoped>
button.ask-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-height: 32px;
  width: 32px;
  padding: 5px;
  border: 0;
  border-radius: 50%;
  color: #6741b6;
  flex: none;
}
button.ask-icon:hover,
button.ask-icon:focus-visible {
  background: #eee8fa;
}
.ask-icon svg {
  width: 18px;
  height: 18px;
}
</style>
