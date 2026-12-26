<script setup lang="ts">
import { tr, displayMessage, language } from "./messages";
type Category = {
  files: number;
  logical: number;
  allocated: number;
  shared: number;
  example: string;
};
type Volume = {
  drive: string;
  logical: number;
  allocated: number;
  shared: number;
  estimate: number;
  categories: Record<string, Category>;
};
export type StorageReport = {
  time: number;
  partial: boolean;
  volumes: Volume[];
  retention?: string[];
};
defineProps<{ report: StorageReport; format: (n: number) => string }>();
const sorted = (v: Volume) =>
  Object.entries(v.categories).sort((a, b) => b[1].allocated - a[1].allocated);
</script>

<template>
  <details v-if="report.volumes.length" class="storage-review">
    <summary>{{ tr(' 按卷查看占用与可释放空间 ') }}<span>{{ tr('{0} 个卷', report.volumes.length) }}</span>
    </summary>
    <p>{{ tr(' 扫描于 {0} · 仅统计已识别的开发缓存、临时副本和审查项。硬链接的实际占用只计一次，虚拟磁盘和容器不计入可释放量。 ', new Date(report.time * 1000).toLocaleString(language())) }}</p>
    <details v-if="report.retention?.length">
      <summary>{{ tr('安装包留存依据') }}</summary>
      <p>{{ tr('按项目、发布目录、产品和平台分组。仅手动清理旧版 MSI 和核实匹配的同目录程序。版本或归属不明的文件保留。') }}</p>
      <p v-for="(line, i) in report.retention" :key="i">{{ displayMessage(line) }}</p>
    </details>
    <p v-if="report.partial" role="status">{{ tr(' 部分文件无法读取，以下统计不完整。可在解除占用后重新扫描。 ') }}</p>
    <section v-for="v in report.volumes" :key="v.drive">
      <h3>
        {{ v.drive }} <span>{{ tr('预计可释放 {0}', displayMessage(format(v.estimate))) }}</span>
      </h3>
      <p>{{ tr(' 逻辑大小 {0} · 实际占用 {1} · 其中共享 {2}', displayMessage(format(v.logical)), displayMessage(format(v.allocated)), displayMessage(format(v.shared))) }}
      </p>
      <table>
        <thead>
          <tr>
            <th>{{ tr('类别与路径示例') }}</th>
            <th>{{ tr('文件数') }}</th>
            <th>{{ tr('逻辑大小') }}</th>
            <th>{{ tr('实际占用') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="[k, c] in sorted(v)" :key="k">
            <td>
              <details>
                <summary>{{ displayMessage(k) }}</summary>
                <small>{{ displayMessage(c.example) }}</small>
              </details>
            </td>
            <td>{{ c.files }}</td>
            <td>{{ displayMessage(format(c.logical)) }}</td>
            <td>{{ displayMessage(format(c.allocated)) }}</td>
          </tr>
        </tbody>
      </table>
      <p>{{ tr(' 如另存一份全部文件，按未压缩内容估算还需 {0}。清理不会自动归档。 ', displayMessage(format(v.logical))) }}</p>
    </section>
  </details>
</template>
<style scoped>
.storage-review {
  margin: 12px 0;
  padding: 14px 16px;
  border: 1px solid var(--line);
  border-radius: 10px;
  font-size: 13px;
  font-variant-numeric: tabular-nums;
}
summary {
  cursor: pointer;
}
.storage-review > summary,
h3 {
  font-weight: 600;
}
span {
  float: right;
  color: var(--purple);
}
p,
small,
th {
  font-size: 12px;
  color: var(--muted);
  line-height: 1.55;
}
small {
  display: block;
  overflow-wrap: anywhere;
  user-select: text;
  margin-top: 6px;
}
h3 {
  font-size: 15px;
  margin-bottom: 6px;
}
section {
  border-top: 1px solid var(--line);
}
table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
}
td,
th {
  padding: 7px 4px;
  text-align: right;
  vertical-align: top;
  border-bottom: 1px solid var(--line);
}
td:first-child,
th:first-child {
  text-align: left;
  width: 42%;
}
</style>
