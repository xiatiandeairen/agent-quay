-- 版本 5：同类命令归类（aq_core::signature::family），首次出现的命令借同类实测估内存（CASE-EST-20）。
-- 旧记录由升级时的代码按 argv 补齐，解析不了的记 '?'（等同没有同类，CASE-STORE-8）。
ALTER TABLE executions ADD COLUMN family TEXT;
CREATE INDEX exec_family ON executions(family, finished_at);
