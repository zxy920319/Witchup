const reasons: Record<string, string> = {
  redirected:
    "检测到缓存路径重定向，未运行默认目录维护。请核对工具的缓存设置。",
  changed: "确认后缓存发生变化，请重新核对。",
  partial: "缓存仅部分可读，请检查权限后重试。",
  missing: "未找到工具，请检查安装位置。",
  protected: "缓存受保护，未运行维护命令。",
};
export function cacheError(error: unknown) {
  return (
    reasons[String(error)] ?? "操作未确认，请核对默认目录、工具安装和文件组件。"
  );
}
export function cacheResult(
  r: { code: number | null; before: number; after: number | null } | null,
) {
  if (!r) return "已取消，未运行命令";
  const change =
    r.after === null
      ? "变化未确认"
      : (r.before >= r.after ? "减少 " : "增加 ") +
        Math.abs(r.before - r.after) +
        " 字节";
  const status =
    r.code === null
      ? "命令超时或中断"
      : r.code !== 0
        ? "工具执行失败"
        : r.after === null
          ? "未能复查容量"
          : "已维护";
  return (
    status +
    " · 退出码 " +
    (r.code ?? "未知") +
    " · " +
    change +
    " · " +
    r.before +
    " → " +
    (r.after ?? "未知") +
    " 字节"
  );
}
