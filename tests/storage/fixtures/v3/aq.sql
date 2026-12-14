-- 0.4.0～0.6.0 的账本（结构版本 3）：用 v0.6.0 自带的迁移 0001～0003 建库，再写入这几个版本会写出的行（含进行中的执行和借用、归不了类的 argv）。写下后冻结。
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE executions (
  id TEXT PRIMARY KEY,
  hash TEXT,
  status TEXT NOT NULL CHECK (status IN ('queued','running','ok','failed','timeout','interrupted','cancelled','rejected')),
  cwd TEXT NOT NULL,
  argv TEXT NOT NULL CHECK (json_valid(argv)),
  profile_key TEXT NOT NULL,
  fingerprint TEXT,
  content_changed INTEGER CHECK (content_changed IN (0,1)),
  heavy INTEGER CHECK (heavy IN (0,1)),
  mem_mb INTEGER,
  disk_mb INTEGER,
  uses_net INTEGER CHECK (uses_net IN (0,1)),
  timeout_s INTEGER,
  submitted_at INTEGER NOT NULL,
  started_at INTEGER,
  finished_at INTEGER,
  pgid INTEGER,
  pgid_started_at INTEGER,
  cancel_requested INTEGER NOT NULL DEFAULT 0 CHECK (cancel_requested IN (0,1)),
  exit_code INTEGER,
  peak_mem_mb INTEGER,
  cpu_avg_cores REAL,
  disk_delta_mb INTEGER, worktree TEXT, disk_reliable INTEGER CHECK (disk_reliable IN (0,1)),
  CHECK (status <> 'running' OR (started_at IS NOT NULL AND pgid IS NOT NULL AND pgid_started_at IS NOT NULL AND heavy IS NOT NULL)),
  CHECK (status IN ('queued','running') OR finished_at IS NOT NULL),
  CHECK ((exit_code IS NOT NULL) = (status IN ('ok','failed'))),
  CHECK (status <> 'ok' OR exit_code = 0),
  CHECK (status <> 'failed' OR exit_code <> 0)
) STRICT;
INSERT INTO executions VALUES('ex_v3_ok',NULL,'ok','/fixture/wt-a','["agb","xcodebuild","-scheme","R100","build"]','pk_build','fp1',0,1,9000,4000,0,7200,1794595300000,1794595300100,1794595900000,2001,1794595300100,0,0,8800,5.5,3900,'/fixture/wt-a',1);
INSERT INTO executions VALUES('ex_v3_failed',NULL,'failed','/fixture/wt-a','["cargo","test","-p","aq-core"]','pk_test','fp1',1,0,1500,0,0,600,1794595310000,1794595310100,1794595320000,2002,1794595310100,0,101,1400,2.0,0,'/fixture/wt-a',0);
INSERT INTO executions VALUES('ex_v3_odd',NULL,'cancelled','/fixture','["FOO=1"]','pk_odd',NULL,NULL,NULL,NULL,NULL,NULL,NULL,1794595320000,NULL,1794595320500,NULL,NULL,0,NULL,NULL,NULL,NULL,NULL,NULL);
INSERT INTO executions VALUES('ex_v3_running','h_run','running','/fixture/wt-b','["xcodebuild","test"]','pk_xt',NULL,NULL,1,12000,2000,0,7200,1794595330000,1794595330100,NULL,2003,1794595330100,0,NULL,NULL,NULL,NULL,'/fixture/wt-b',NULL);
INSERT INTO executions VALUES('ex_v3_queued','h_q','queued','/fixture/wt-b','["cargo","build"]','pk_cb',NULL,NULL,NULL,NULL,NULL,NULL,NULL,1794595340000,NULL,NULL,NULL,NULL,0,NULL,NULL,NULL,NULL,'/fixture/wt-b',NULL);
CREATE TABLE profiles (
  profile_key TEXT PRIMARY KEY,
  signature TEXT NOT NULL,
  heavy INTEGER NOT NULL CHECK (heavy IN (0,1)),
  mem_mb INTEGER NOT NULL,
  disk_mb INTEGER NOT NULL,
  uses_net INTEGER NOT NULL CHECK (uses_net IN (0,1)),
  est_s INTEGER NOT NULL,
  ai_output TEXT NOT NULL
) STRICT;
CREATE TABLE holds (
  id TEXT PRIMARY KEY,
  status TEXT NOT NULL CHECK (status IN ('waiting','held','released','reclaimed','rejected')),
  request TEXT NOT NULL CHECK (json_valid(request)),
  owner_pid INTEGER NOT NULL,
  owner_started_at INTEGER NOT NULL,
  requested_at INTEGER NOT NULL,
  acquired_at INTEGER,
  ended_at INTEGER,
  CHECK (status <> 'held' OR acquired_at IS NOT NULL),
  CHECK (status IN ('waiting','held') OR ended_at IS NOT NULL)
) STRICT;
INSERT INTO holds VALUES('hd_v3_held','held','{"devices":["ios-sim","browser"],"accounts":["zhang0003"]}',3001,1794595200000,1794595350000,1794595351000,NULL);
INSERT INTO holds VALUES('hd_v3_waiting','waiting','{"devices":["android-emu"],"accounts":[],"exclude":["emulator-5554"]}',3002,1794595200000,1794595360000,NULL,NULL);
INSERT INTO holds VALUES('hd_v3_released','released','{"devices":["ios-device"],"accounts":[]}',3003,1794595200000,1794595100000,1794595101000,1794595200000);
CREATE TABLE hold_accounts (
  account TEXT PRIMARY KEY,
  hold_id TEXT NOT NULL REFERENCES holds(id) ON DELETE CASCADE
) STRICT;
INSERT INTO hold_accounts VALUES('zhang0003','hd_v3_held');
CREATE TABLE hold_devices (
  hold_id TEXT NOT NULL REFERENCES holds(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  type TEXT NOT NULL CHECK (type IN ('ios-sim','android-emu','ios-device','android-device','browser','desktop')),
  device TEXT,
  PRIMARY KEY (hold_id, seq)
) STRICT;
INSERT INTO hold_devices VALUES('hd_v3_held',1,'ios-sim','AAAAAAAA-1111-2222-3333-444444444444');
INSERT INTO hold_devices VALUES('hd_v3_held',2,'browser','aq-3f9a1c2b-hd_v3_held-2');
CREATE TRIGGER executions_terminal_immutable BEFORE UPDATE OF status ON executions
WHEN OLD.status IN ('ok','failed','timeout','interrupted','cancelled','rejected') AND NEW.status <> OLD.status
BEGIN SELECT RAISE(ABORT, 'terminal status is immutable'); END;
CREATE TRIGGER holds_terminal_immutable BEFORE UPDATE OF status ON holds
WHEN OLD.status IN ('released','reclaimed','rejected') AND NEW.status <> OLD.status
BEGIN SELECT RAISE(ABORT, 'terminal status is immutable'); END;
CREATE UNIQUE INDEX one_inflight ON executions(hash) WHERE status IN ('queued','running');
CREATE INDEX exec_queue ON executions(status, submitted_at);
CREATE INDEX exec_profile ON executions(profile_key, finished_at);
CREATE INDEX hold_queue ON holds(status, requested_at);
CREATE UNIQUE INDEX one_device_holder ON hold_devices(device);
CREATE INDEX exec_worktree ON executions(profile_key, worktree, finished_at);
COMMIT;
