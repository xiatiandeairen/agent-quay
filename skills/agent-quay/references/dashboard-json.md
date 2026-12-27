# 给程序读的全机情况

`aq status --top --json` 打印一个 JSON 对象就退出，给看板和脚本用；查自己的任务用 `aq status`，它更短。

- 顶层：`running`、`queued`、`held`、`cpu_pct`、`mem_pct`、`disk_pct`、`heavy_used`、`heavy_slots`、`mem_pressure`（系统报的内存压力：`normal`、`warn`、`critical`）、`swapping`（正在往磁盘换出）。
- `tasks[]`：`id`、`status`、`secs`（在跑或排队了多久）、`what`（完整命令）、`wait`（在等什么，英文词，没有时为空列表）、`place`（排第几，从 1 起，任务和借用排在同一个队里；不在排队时为 null）、`first`（用户排到最前的）、`heavy`（是不是重任务，还没估出来时为 null）。
- `holds[]`：`id`、`status`、`secs`、`what`、`owner_pid`（认不出借用者时为 null）、`devices`（`type`、`id`，还没分到或还没建好时 `id` 为 null）、`accounts`、`wait`、`place`、`first`。
