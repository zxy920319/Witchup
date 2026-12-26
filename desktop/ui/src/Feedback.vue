<script setup lang="ts">
import { displayMessage } from "./messages";
import { ref, watch, nextTick } from "vue";
import { CircleCheck, CircleAlert, Info, TriangleAlert } from "@lucide/vue";
const props = defineProps<{
  tone: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
  reveal?: boolean;
  urgent?: boolean;
}>();
const icons = {
  info: Info,
  success: CircleCheck,
  warning: TriangleAlert,
  error: CircleAlert,
};
const root = ref<HTMLElement>();
// Only follow direct actions. Polling updates must never move the user's scroll position.
watch(
  () => [props.title, props.detail],
  async () => {
    if (!props.reveal) return;
    await nextTick();
    const el = root.value;
    if (
      el?.isConnected &&
      !document.hidden &&
      !el.closest("[inert]") &&
      (!document.querySelector("dialog[open]") || el.closest("dialog[open]"))
    )
      el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  },
  { immediate: true },
);
</script>
<template>
  <div ref="root" class="wu-feedback" :data-tone="tone">
    <component :is="icons[tone]" aria-hidden="true" />
    <div
      class="feedback-copy"
      :role="urgent ? 'alert' : 'status'"
      aria-atomic="true"
    >
      <b>{{ displayMessage(title) }}</b>
      <div v-if="detail">{{ displayMessage(detail) }}</div>
    </div>
    <div class="feedback-actions" v-if="$slots.default"><slot /></div>
  </div>
</template>
<style scoped>
.wu-feedback {
  --bg: #f2effa;
  --fg: #443268;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 12px;
  min-width: 0;
  padding: 12px 16px;
  background: var(--bg);
  color: var(--fg);
  font-size: 14px;
  line-height: 1.55;
  border-radius: 10px;
  scroll-margin-block: 16px;
}
[data-tone="success"] {
  --bg: #ecf8f1;
  --fg: #176341;
}
[data-tone="warning"] {
  --bg: #fff3e1;
  --fg: #754010;
}
[data-tone="error"] {
  --bg: #fff2ee;
  --fg: #862d26;
}
.feedback-copy {
  flex: 1 1 210px;
  min-width: 0;
  overflow-wrap: anywhere;
}
.feedback-copy b {
  display: block;
  font-size: 15px;
}
.feedback-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-inline-start: auto;
}
.feedback-actions :slotted(button) {
  background: #fff;
  border: 1px solid #d5cae7;
  padding: 7px 13px;
  color: #512f99;
  font: inherit;
  font-weight: 600;
  min-height: 36px;
}
.feedback-actions :slotted(button:hover) {
  background: #f6f3ff;
  border-color: #966dd0;
}
.feedback-actions :slotted(button.primary) {
  background: #6142b8;
  color: white;
  border: 0;
}
.feedback-actions :slotted(button.primary:hover) {
  background: #4a2d96;
}
</style>
