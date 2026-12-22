export function scanTime(seconds: number, now = new Date()) {
  const d = new Date(seconds * 1000);
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const yesterday = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate() - 1,
  );
  const clock = d.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  if (d.toDateString() === start.toDateString()) return "今天 " + clock;
  if (d.toDateString() === yesterday.toDateString()) return "昨天 " + clock;
  return (
    (d.getFullYear() === now.getFullYear() ? "" : d.getFullYear() + " 年 ") +
    (d.getMonth() + 1) +
    " 月 " +
    d.getDate() +
    " 日"
  );
}
