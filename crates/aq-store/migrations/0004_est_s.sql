-- 版本 4：评估出的预计时长（秒），放行时据此判小任务（CASE-QUEUE-14、CASE-QUEUE-15）。
-- 首次见到的命令（没有实测可依）和旧记录为空，按「不是小任务」处理。
ALTER TABLE executions ADD COLUMN est_s INTEGER;
