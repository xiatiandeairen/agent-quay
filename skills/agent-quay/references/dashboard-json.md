# 给程序读的全机情况

`aq status --top --json` 打印一个 JSON 对象就退出，给看板和脚本用；查自己的任务用 `aq status`，它更短。

- 顶层：`running`、`queued`、`held`、`cpu_pct`、`mem_pct`、`disk_pct`、`heavy_used`、`heavy_slots`。
- `tasks[]`：`id`、`status`、`secs`（在跑或排队了多久）、`what`（完整命令）、`wait`（在等什么，英文词，没有时为空列表）。
- `holds[]`：`id`、`status`、`secs`、`what`、`owner_pid`（认不出借用者时为 null）、`devices`（`type`、`id`，还没分到或还没建好时 `id` 为 null）、`accounts`。
