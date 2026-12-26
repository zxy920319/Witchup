<script setup lang="ts">
import { tr, displayMessage } from "./messages";
import { onMounted, onBeforeUnmount, ref, watch } from "vue";
import { CircleCheck, CircleAlert, Info, X } from "@lucide/vue";
const props = defineProps<{
  message: string;
  tone: "success" | "warning" | "info";
  persistent?: boolean;
}>();
const emit = defineEmits<{ dismiss: [] }>();
const root = ref<HTMLElement>();
let timer = 0;
function pause() {
  clearTimeout(timer);
}
function resumeAfterFocus() {
  queueMicrotask(schedule);
}
function schedule() {
  pause();
  if (
    props.persistent ||
    document.hidden ||
    !document.hasFocus() ||
    root.value?.matches(":hover, :focus-within") ||
    document.querySelector("dialog[open]")
  )
    return;
  timer = window.setTimeout(() => {
    if (!document.querySelector("dialog[open]")) emit("dismiss");
  }, 6000);
}
watch(() => props.message, schedule, { flush: "post" });
onMounted(() => {
  document.addEventListener("close", schedule, true);
  window.addEventListener("blur", pause);
  window.addEventListener("focus", schedule);
  document.addEventListener("visibilitychange", schedule);
  schedule();
});
onBeforeUnmount(() => {
  pause();
  document.removeEventListener("close", schedule, true);
  window.removeEventListener("blur", pause);
  window.removeEventListener("focus", schedule);
  document.removeEventListener("visibilitychange", schedule);
});
</script>
<template>
  <div
    class="notice-toast"
    ref="root"
    :data-tone="tone"
    @mouseenter="pause"
    @mouseleave="schedule"
    @focusin="pause"
    @focusout="resumeAfterFocus"
  >
    <component
      :is="
        tone === 'success'
          ? CircleCheck
          : tone === 'warning'
            ? CircleAlert
            : Info
      "
      aria-hidden="true"
    />
    <span role="status" aria-atomic="true">{{ displayMessage(message) }}</span>
    <button type="button" :aria-label="tr('关闭提示')" @click="emit('dismiss')">
      <X />
    </button>
  </div>
</template>
<style scoped>
.notice-toast {
  position: fixed;
  inset: auto 20px 20px auto;
  z-index: 30;
  display: flex;
  align-items: center;
  gap: 10px;
  max-width: min(440px, calc(100vw - 40px));
  padding: 10px 12px 10px 16px;
  border-radius: 12px;
  background: #2a223b;
  color: #fff;
  box-shadow: 0 12px 32px rgb(34 21 68 / 24%);
}
.notice-toast span {
  color: inherit;
  font-size: 14px;
  line-height: 1.55;
  overflow-wrap: anywhere;
}
[data-tone="success"] > svg {
  color: #91e4bf;
}
[data-tone="warning"] > svg {
  color: #ffd597;
}
.notice-toast button {
  justify-content: center;
  background: #ffffff19;
  color: inherit;
  width: 32px;
  height: 32px;
  padding: 0;
  flex: none;
  border-radius: 50%;
}
.notice-toast button:hover {
  background: #ffffff36;
}
.notice-toast button:focus-visible {
  outline-color: #d3c5ff;
}
@media (prefers-reduced-motion: no-preference) {
  .notice-toast {
    animation: appear 160ms ease-out;
  }
  @keyframes appear {
    from {
      opacity: 0;
      transform: translateY(5px);
    }
  }
}
</style>
