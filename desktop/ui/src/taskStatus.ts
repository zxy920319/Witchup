export const taskStatus = {
  checking: "核对本机组件与设备授权…",
  waiting: "等待 Hub 发送受托任务",
  review: "请核对本次请求",
  starting: "正在复核授权并启动",
  running: "正在运行",
  change_review: "提案已核验，请确认是否写入",
  applying: "正在复核工作树并应用修改",
  applied: "已核对文件改动，尚待测试和验收",
  stopping: "正在停止，等待确认进程退出",
  reconciling: "正在核对 Hub 回执",
  declined: "已拒绝本次任务",
  withdrawn: "已停止等待，租约已撤回",
  stopped_pending: "本机进程已退出，Hub 停止回执待同步。",
  stopped: "已确认进程退出，停止回执已送达",
  proposed: "单轮提案已送达，未应用更改",
  unknown: "结果待核对。请保留本机记录，勿重复派发。",
};
export function taskMessage(phase: keyof typeof taskStatus, native = false) {
  return native && phase === "proposed"
    ? "已向 Hub 发送完成回执"
    : taskStatus[phase];
}
