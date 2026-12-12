//! Versioned, transactional migrations with explicit down steps (REQ-DATA-002).
//! Each step runs in one IMMEDIATE transaction together with its `schema_migrations` row, so a
//! failing step leaves the previous version intact.

use crate::db_err;
use jarvis_contracts::{ErrorCode, JarvisError};
use rusqlite::{Connection, TransactionBehavior};

pub struct Migration {
    pub version: u32,
    pub up: &'static str,
    pub down: &'static str,
}

pub const LATEST: u32 = 57;

pub static MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        up: "
        CREATE TABLE sessions(id TEXT PRIMARY KEY, owner TEXT NOT NULL, created_at INTEGER NOT NULL);
        CREATE TABLE tasks(
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(id),
            state TEXT NOT NULL,
            revision INTEGER NOT NULL,
            deadline INTEGER NOT NULL);
        CREATE INDEX idx_tasks_session ON tasks(session_id);
        CREATE TABLE events(
            id TEXT PRIMARY KEY,
            aggregate_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            payload BLOB NOT NULL,
            UNIQUE(aggregate_id, seq));
        CREATE TABLE outbox(event_id TEXT PRIMARY KEY REFERENCES events(id), delivered_at INTEGER);
        CREATE TABLE approvals(id TEXT PRIMARY KEY, action_hash TEXT NOT NULL, expires_at INTEGER NOT NULL);
        CREATE TABLE memories(
            id TEXT PRIMARY KEY, type TEXT NOT NULL, provenance TEXT NOT NULL,
            valid_from INTEGER NOT NULL, valid_to INTEGER);
        CREATE TABLE edges(
            src TEXT NOT NULL REFERENCES memories(id),
            dst TEXT NOT NULL REFERENCES memories(id),
            predicate TEXT NOT NULL,
            PRIMARY KEY(src, dst, predicate));
        CREATE TABLE objects(
            id TEXT PRIMARY KEY, sha256 TEXT NOT NULL, size INTEGER NOT NULL,
            content BLOB NOT NULL, created_at INTEGER NOT NULL);
        CREATE TABLE derived_index(
            term TEXT NOT NULL,
            object_id TEXT NOT NULL REFERENCES objects(id) ON DELETE CASCADE,
            PRIMARY KEY(term, object_id));
        ",
        down: "
        DROP TABLE derived_index; DROP TABLE objects; DROP TABLE edges; DROP TABLE memories;
        DROP TABLE approvals; DROP TABLE outbox; DROP TABLE events;
        DROP INDEX idx_tasks_session; DROP TABLE tasks; DROP TABLE sessions;
        ",
    },
    Migration {
        // Idempotency keys for effectful requests (REQ-COMMUNICATION-003); used by later slices.
        version: 2,
        up: "
        ALTER TABLE tasks ADD COLUMN idempotency_key TEXT;
        CREATE UNIQUE INDEX idx_tasks_idempotency ON tasks(session_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
        ",
        down: "
        DROP INDEX idx_tasks_idempotency;
        ALTER TABLE tasks DROP COLUMN idempotency_key;
        ",
    },
    Migration {
        // Event bus bookkeeping (REQ-COMMUNICATION-002): retry state on the outbox, consumer dedup.
        version: 3,
        up: "
        ALTER TABLE events ADD COLUMN kind TEXT NOT NULL DEFAULT '';
        ALTER TABLE events ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE outbox ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE outbox ADD COLUMN next_attempt_at INTEGER NOT NULL DEFAULT 0;
        CREATE TABLE consumed(
            consumer TEXT NOT NULL,
            event_id TEXT NOT NULL REFERENCES events(id),
            processed_at INTEGER NOT NULL,
            PRIMARY KEY(consumer, event_id));
        CREATE INDEX idx_outbox_pending ON outbox(delivered_at) WHERE delivered_at IS NULL;
        ",
        down: "
        DROP INDEX idx_outbox_pending;
        DROP TABLE consumed;
        ALTER TABLE outbox DROP COLUMN next_attempt_at;
        ALTER TABLE outbox DROP COLUMN attempts;
        ALTER TABLE events DROP COLUMN created_at;
        ALTER TABLE events DROP COLUMN kind;
        ",
    },
    Migration {
        // Durable intent/result records, checkpoints, reconciliation and incidents (S5).
        version: 4,
        up: "
        CREATE TABLE effect_log(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(id),
            tool TEXT NOT NULL,
            arg_hash TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('INTENT','DONE')),
            result_hash TEXT,
            created_at INTEGER NOT NULL,
            completed_at INTEGER,
            UNIQUE(task_id, tool, arg_hash));
        CREATE TABLE checkpoints(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id TEXT NOT NULL REFERENCES tasks(id),
            label TEXT NOT NULL,
            created_at INTEGER NOT NULL);
        CREATE INDEX idx_checkpoints_task ON checkpoints(task_id);
        CREATE TABLE reconciliations(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(id),
            reason TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('OPEN','RESOLVED')),
            resolution TEXT,
            created_at INTEGER NOT NULL,
            resolved_at INTEGER);
        CREATE UNIQUE INDEX idx_recon_open ON reconciliations(task_id) WHERE state = 'OPEN';
        CREATE TABLE incidents(
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            detail TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            resolved_at INTEGER);
        CREATE TABLE notifications(
            id TEXT PRIMARY KEY,
            incident_id TEXT NOT NULL REFERENCES incidents(id),
            channel TEXT NOT NULL,
            created_at INTEGER NOT NULL);
        ",
        down: "
        DROP TABLE notifications; DROP TABLE incidents;
        DROP INDEX idx_recon_open; DROP TABLE reconciliations;
        DROP INDEX idx_checkpoints_task; DROP TABLE checkpoints;
        DROP TABLE effect_log;
        ",
    },
    Migration {
        // Approvals bound to action hash, actor, nonce and expiry; single use (REQ-SECURITY-002).
        version: 5,
        up: "
        ALTER TABLE approvals ADD COLUMN actor TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN target TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN nonce_hash TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN state TEXT NOT NULL DEFAULT 'PENDING';
        ALTER TABLE approvals ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE approvals ADD COLUMN decided_at INTEGER;
        ALTER TABLE approvals ADD COLUMN consumed_at INTEGER;
        CREATE INDEX idx_approvals_state ON approvals(state);
        ",
        down: "
        DROP INDEX idx_approvals_state;
        ALTER TABLE approvals DROP COLUMN consumed_at;
        ALTER TABLE approvals DROP COLUMN decided_at;
        ALTER TABLE approvals DROP COLUMN created_at;
        ALTER TABLE approvals DROP COLUMN state;
        ALTER TABLE approvals DROP COLUMN nonce_hash;
        ALTER TABLE approvals DROP COLUMN target;
        ALTER TABLE approvals DROP COLUMN actor;
        ",
    },
    Migration {
        // User-controlled connectors with revocation, and payload-free transfer metadata (S7).
        version: 6,
        up: "
        CREATE TABLE connectors(
            name TEXT PRIMARY KEY,
            scopes TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED')),
            credential_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            revoked_at INTEGER);
        CREATE TABLE transfers(
            id TEXT PRIMARY KEY,
            destination TEXT NOT NULL,
            class TEXT NOT NULL,
            redactions INTEGER NOT NULL,
            bytes INTEGER NOT NULL,
            created_at INTEGER NOT NULL);
        ",
        down: "
        DROP TABLE transfers; DROP TABLE connectors;
        ",
    },
    Migration {
        // Interactive work is served before background work under load (REQ-PERFORMANCE-001).
        version: 7,
        up: "ALTER TABLE tasks ADD COLUMN priority TEXT NOT NULL DEFAULT 'INTERACTIVE';",
        down: "ALTER TABLE tasks DROP COLUMN priority;",
    },
    Migration {
        // Budgets, atomic reservations and reconciled usage for model calls (REQ-AI-GATEWAY-003).
        version: 8,
        up: "
        CREATE TABLE budgets(
            scope TEXT NOT NULL CHECK(scope IN ('total','provider','model','agent','task')),
            subject TEXT NOT NULL,
            window TEXT NOT NULL CHECK(window IN ('day','month','lifetime')),
            currency TEXT NOT NULL,
            limit_micros INTEGER NOT NULL CHECK(limit_micros >= 0),
            max_concurrent INTEGER CHECK(max_concurrent IS NULL OR max_concurrent >= 0),
            PRIMARY KEY(scope, subject, window));
        CREATE TABLE price_caps(
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            currency TEXT NOT NULL,
            micros_per_request INTEGER NOT NULL CHECK(micros_per_request > 0),
            PRIMARY KEY(provider, model));
        CREATE TABLE reservations(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            agent TEXT NOT NULL,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            currency TEXT NOT NULL,
            micros INTEGER NOT NULL CHECK(micros >= 0),
            state TEXT NOT NULL CHECK(state IN ('RESERVED','RECONCILED','RELEASED','EXPIRED')),
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            actual_micros INTEGER);
        CREATE INDEX idx_reservations_active ON reservations(state, expires_at);
        CREATE TABLE usage(
            id TEXT PRIMARY KEY,
            reservation_id TEXT NOT NULL REFERENCES reservations(id),
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            agent TEXT NOT NULL,
            task_id TEXT NOT NULL,
            currency TEXT NOT NULL,
            input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            micros INTEGER NOT NULL CHECK(micros >= 0),
            estimated INTEGER NOT NULL DEFAULT 0,
            overrun INTEGER NOT NULL DEFAULT 0,
            price_as_of INTEGER,
            created_at INTEGER NOT NULL);
        CREATE INDEX idx_usage_created ON usage(created_at);
        ",
        down: "
        DROP INDEX idx_usage_created; DROP TABLE usage;
        DROP INDEX idx_reservations_active; DROP TABLE reservations;
        DROP TABLE price_caps; DROP TABLE budgets;
        ",
    },
    Migration {
        // Encryption at rest for objects (REQ-DATA-001), identity profiles and self-model snapshots
        // (REQ-COGNITIVE-003). `objects.key_id` is NULL for plaintext rows.
        version: 9,
        up: "
        ALTER TABLE objects ADD COLUMN key_id TEXT;
        CREATE TABLE identity_profiles(
            version INTEGER PRIMARY KEY, body TEXT NOT NULL, note TEXT NOT NULL,
            created_at INTEGER NOT NULL);
        CREATE TABLE identity_active(
            id INTEGER PRIMARY KEY CHECK(id = 1),
            version INTEGER NOT NULL REFERENCES identity_profiles(version));
        CREATE TABLE self_model(
            id INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT NOT NULL, created_at INTEGER NOT NULL);
        ",
        // Refuses (the guard insert violates NOT NULL, the whole migration rolls back) while encrypted
        // objects exist: dropping the key column would leave unreadable ciphertext behind.
        down: "
        CREATE TABLE rollback_guard(x INTEGER NOT NULL);
        INSERT INTO rollback_guard SELECT NULL WHERE EXISTS(SELECT 1 FROM objects WHERE key_id IS NOT NULL);
        DROP TABLE rollback_guard;
        DROP TABLE self_model; DROP TABLE identity_active; DROP TABLE identity_profiles;
        ALTER TABLE objects DROP COLUMN key_id;
        ",
    },
    Migration {
        // Proactivity (REQ-COGNITIVE-004): who started a task, the owner's runtime policy switch
        // (default off), persistent triggers and concise decision records.
        version: 10,
        up: "
        ALTER TABLE tasks ADD COLUMN origin TEXT NOT NULL DEFAULT 'owner';
        CREATE TABLE proactive_policy(
            id INTEGER PRIMARY KEY CHECK(id = 1), enabled INTEGER NOT NULL, changed_at INTEGER NOT NULL);
        INSERT INTO proactive_policy(id, enabled, changed_at) VALUES (1, 0, 0);
        CREATE TABLE proactive_triggers(
            id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL CHECK(kind IN ('schedule', 'event')),
            interval_ms INTEGER, next_run INTEGER, payload TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1, last_status TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL);
        CREATE TABLE decisions(
            id TEXT PRIMARY KEY, trigger_id TEXT, task_id TEXT, outcome TEXT NOT NULL,
            rationale TEXT NOT NULL, sources TEXT NOT NULL, tools TEXT NOT NULL,
            uncertainty TEXT NOT NULL, cost_micros INTEGER NOT NULL DEFAULT 0,
            currency TEXT NOT NULL DEFAULT 'EUR', created_at INTEGER NOT NULL);
        CREATE INDEX idx_decisions_created ON decisions(created_at);
        ",
        // Refused while autonomous work is pending: without the origin column it would look like
        // the owner's own work and run regardless of the policy.
        down: "
        CREATE TABLE rollback_guard10(x INTEGER NOT NULL);
        INSERT INTO rollback_guard10 SELECT NULL WHERE EXISTS(
            SELECT 1 FROM tasks WHERE origin = 'autonomous' AND state IN ('QUEUED', 'RUNNING'));
        DROP TABLE rollback_guard10;
        DROP INDEX idx_decisions_created; DROP TABLE decisions; DROP TABLE proactive_triggers;
        DROP TABLE proactive_policy;
        ALTER TABLE tasks DROP COLUMN origin;
        ",
    },
    Migration {
        // Streams and API idempotency (REQ-COMMUNICATION-003): a global, gap-free-in-order position
        // for every event (`gseq`, assigned by a trigger; it stays stable across VACUUM, unlike
        // rowid) and durable request de-duplication that survives restarts.
        version: 11,
        up: "
        ALTER TABLE events ADD COLUMN gseq INTEGER;
        UPDATE events SET gseq = rowid;
        CREATE UNIQUE INDEX idx_events_gseq ON events(gseq);
        CREATE TRIGGER events_gseq AFTER INSERT ON events WHEN NEW.gseq IS NULL
        BEGIN
            UPDATE events SET gseq = (SELECT COALESCE(MAX(gseq), 0) + 1 FROM events) WHERE id = NEW.id;
        END;
        CREATE TABLE api_idempotency(
            actor TEXT NOT NULL, key TEXT NOT NULL, method TEXT NOT NULL, req_hash TEXT NOT NULL,
            response BLOB, created_at INTEGER NOT NULL,
            PRIMARY KEY(actor, key));
        ",
        down: "
        DROP TABLE api_idempotency;
        DROP TRIGGER events_gseq; DROP INDEX idx_events_gseq;
        ALTER TABLE events DROP COLUMN gseq;
        ",
    },
    Migration {
        // What the owner sees when asked to approve (REQ-UX-003): the tool, its parameters, a risk
        // label and a short summary, next to the hash the approval is bound to.
        version: 12,
        up: "
        ALTER TABLE approvals ADD COLUMN tool TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN risk TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN params TEXT NOT NULL DEFAULT '{}';
        ALTER TABLE approvals ADD COLUMN summary TEXT NOT NULL DEFAULT '';
        ALTER TABLE approvals ADD COLUMN task_id TEXT;
        ",
        down: "
        ALTER TABLE approvals DROP COLUMN task_id;
        ALTER TABLE approvals DROP COLUMN summary;
        ALTER TABLE approvals DROP COLUMN params;
        ALTER TABLE approvals DROP COLUMN risk;
        ALTER TABLE approvals DROP COLUMN tool;
        ",
    },
    Migration {
        // The workspace (REQ-UX-002): projects, conversations, messages and artifacts (their content is
        // stored as objects, so it is encrypted at rest when a cipher is installed), the tasks of a
        // project and what a running task reports as progress.
        version: 13,
        up: "
        CREATE TABLE projects(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE conversations(
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            title TEXT NOT NULL, created_at INTEGER NOT NULL);
        CREATE TABLE messages(
            id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'system')),
            format TEXT NOT NULL CHECK(format IN ('text', 'markdown', 'code', 'html', 'table', 'chart')),
            object_id TEXT NOT NULL REFERENCES objects(id), created_at INTEGER NOT NULL);
        CREATE INDEX idx_messages_conv ON messages(conversation_id, created_at);
        CREATE TABLE artifacts(
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL, media_type TEXT NOT NULL, object_id TEXT NOT NULL REFERENCES objects(id),
            size INTEGER NOT NULL, created_at INTEGER NOT NULL);
        CREATE TABLE project_tasks(
            task_id TEXT PRIMARY KEY REFERENCES tasks(id), project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            title TEXT NOT NULL, created_at INTEGER NOT NULL);
        CREATE TABLE task_progress(
            id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL REFERENCES tasks(id),
            percent INTEGER NOT NULL CHECK(percent BETWEEN 0 AND 100), note TEXT NOT NULL,
            created_at INTEGER NOT NULL);
        CREATE INDEX idx_progress_task ON task_progress(task_id, id);
        ",
        down: "
        DROP INDEX idx_progress_task; DROP TABLE task_progress; DROP TABLE project_tasks;
        DROP TABLE artifacts; DROP INDEX idx_messages_conv; DROP TABLE messages;
        DROP TABLE conversations; DROP TABLE projects;
        ",
    },
    Migration {
        // Capture permissions (REQ-PRIVACY-002, REQ-AMBIENT-ASSISTANT-002): what the owner has granted,
        // denied or revoked for the microphone, the screen, accessibility and folders; every capture
        // that was opened (so its state is visible and survives a restart); and how long each class of
        // stored data is kept.
        version: 14,
        up: "
        CREATE TABLE permissions(
            kind TEXT NOT NULL CHECK(kind IN ('microphone', 'screen', 'accessibility', 'folder')),
            scope TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('GRANTED', 'DENIED', 'REVOKED')),
            updated_at INTEGER NOT NULL, expires_at INTEGER,
            PRIMARY KEY(kind, scope));
        CREATE TABLE capture_sessions(
            id TEXT PRIMARY KEY, kind TEXT NOT NULL, scope TEXT NOT NULL,
            started_at INTEGER NOT NULL, ended_at INTEGER, end_reason TEXT);
        CREATE INDEX idx_capture_open ON capture_sessions(ended_at);
        CREATE TABLE retention(
            class TEXT PRIMARY KEY, days INTEGER NOT NULL CHECK(days BETWEEN 1 AND 3650));
        ",
        down: "
        DROP TABLE retention; DROP INDEX idx_capture_open; DROP TABLE capture_sessions; DROP TABLE permissions;
        ",
    },
    Migration {
        // Audio (REQ-VOICE-003): raw audio is discarded unless the owner opts in; with the opt-in a
        // finished session is kept as one encrypted object, listed here with its length.
        version: 15,
        up: "
        CREATE TABLE audio_settings(
            id INTEGER PRIMARY KEY CHECK(id = 1), keep_raw INTEGER NOT NULL DEFAULT 0 CHECK(keep_raw IN (0, 1)));
        INSERT INTO audio_settings(id, keep_raw) VALUES (1, 0);
        CREATE TABLE audio_recordings(
            id TEXT PRIMARY KEY, object_id TEXT NOT NULL REFERENCES objects(id),
            rate INTEGER NOT NULL, duration_ms INTEGER NOT NULL, created_at INTEGER NOT NULL);
        ",
        down: "
        DROP TABLE audio_recordings; DROP TABLE audio_settings;
        ",
    },
    Migration {
        // Voice input settings (REQ-VOICE-001): the wake word is off by default, and while it is off
        // nothing listens in the background.
        version: 16,
        up: "
        CREATE TABLE voice_settings(
            id INTEGER PRIMARY KEY CHECK(id = 1),
            wake_enabled INTEGER NOT NULL DEFAULT 0 CHECK(wake_enabled IN (0, 1)),
            sensitivity INTEGER NOT NULL DEFAULT 5 CHECK(sensitivity BETWEEN 1 AND 10));
        INSERT INTO voice_settings(id) VALUES (1);
        ",
        down: "DROP TABLE voice_settings;",
    },
    Migration {
        // Voice output settings (REQ-VOICE-002): which voice, how fast, how high, how expressive, and
        // whether a cloud voice may be used when the local one fails (off by default).
        version: 17,
        up: "
        ALTER TABLE voice_settings ADD COLUMN tts_voice TEXT;
        ALTER TABLE voice_settings ADD COLUMN tts_rate INTEGER NOT NULL DEFAULT 175 CHECK(tts_rate BETWEEN 80 AND 400);
        ALTER TABLE voice_settings ADD COLUMN tts_pitch INTEGER NOT NULL DEFAULT 50 CHECK(tts_pitch BETWEEN 0 AND 100);
        ALTER TABLE voice_settings ADD COLUMN tts_expressivity INTEGER NOT NULL DEFAULT 50 CHECK(tts_expressivity BETWEEN 0 AND 100);
        ALTER TABLE voice_settings ADD COLUMN cloud_fallback INTEGER NOT NULL DEFAULT 0 CHECK(cloud_fallback IN (0, 1));
        ",
        down: "
        ALTER TABLE voice_settings DROP COLUMN cloud_fallback;
        ALTER TABLE voice_settings DROP COLUMN tts_expressivity;
        ALTER TABLE voice_settings DROP COLUMN tts_pitch;
        ALTER TABLE voice_settings DROP COLUMN tts_rate;
        ALTER TABLE voice_settings DROP COLUMN tts_voice;
        ",
    },
    Migration {
        // Notification preferences (REQ-AMBIENT-ASSISTANT-001): quiet hours as minutes of the local day
        // (the window may cross midnight). Off by default.
        version: 18,
        up: "
        CREATE TABLE notify_settings(
            id INTEGER PRIMARY KEY CHECK(id = 1),
            quiet_enabled INTEGER NOT NULL DEFAULT 0 CHECK(quiet_enabled IN (0, 1)),
            quiet_start INTEGER NOT NULL DEFAULT 1320 CHECK(quiet_start BETWEEN 0 AND 1439),
            quiet_end INTEGER NOT NULL DEFAULT 420 CHECK(quiet_end BETWEEN 0 AND 1439));
        INSERT INTO notify_settings(id) VALUES (1);
        ",
        down: "DROP TABLE notify_settings;",
    },
    Migration {
        // Screen perception settings (REQ-AMBIENT-ASSISTANT-002): apps whose windows are never captured
        // (password managers, authentication prompts) and whether images (not only text) may be taken.
        version: 19,
        up: "
        CREATE TABLE screen_denied_apps(pattern TEXT PRIMARY KEY);
        INSERT INTO screen_denied_apps(pattern) VALUES
            ('com.apple.keychainaccess'), ('com.apple.Passwords'), ('com.apple.SecurityAgent'),
            ('com.apple.loginwindow'), ('com.1password.*'), ('com.agilebits.*'),
            ('com.bitwarden.*'), ('org.keepassxc.*'), ('com.lastpass.*'), ('com.dashlane.*');
        CREATE TABLE screen_settings(
            id INTEGER PRIMARY KEY CHECK(id = 1),
            images INTEGER NOT NULL DEFAULT 0 CHECK(images IN (0, 1)));
        INSERT INTO screen_settings(id) VALUES (1);
        ",
        down: "DROP TABLE screen_settings; DROP TABLE screen_denied_apps;",
    },
    Migration {
        // Durable workflow runs (REQ-WORKFLOW-001/003): a run, its steps with their results (the
        // checkpoints) and the dependency edges. `revision` is the compare-and-swap counter.
        version: 20,
        up: "
        CREATE TABLE wf_runs(
            id TEXT PRIMARY KEY,
            state TEXT NOT NULL CHECK(state IN ('QUEUED','RUNNING','PAUSED','RECONCILING','CANCELLED','SUCCEEDED','FAILED')),
            revision INTEGER NOT NULL,
            priority INTEGER NOT NULL,
            deadline_ms INTEGER NOT NULL,
            cancel_requested INTEGER NOT NULL DEFAULT 0,
            checkpoint_schema INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL);
        CREATE TABLE wf_steps(
            run_id TEXT NOT NULL REFERENCES wf_runs(id),
            name TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('PENDING','RUNNING','RECONCILING','SUCCEEDED','FAILED','SKIPPED')),
            priority INTEGER NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            max_attempts INTEGER NOT NULL,
            next_eligible_ms INTEGER NOT NULL DEFAULT 0,
            when_dep TEXT,
            when_result TEXT,
            result TEXT,
            PRIMARY KEY(run_id, name));
        CREATE TABLE wf_edges(
            run_id TEXT NOT NULL REFERENCES wf_runs(id),
            step TEXT NOT NULL,
            depends_on TEXT NOT NULL,
            PRIMARY KEY(run_id, step, depends_on));
        ",
        down: "DROP TABLE wf_edges; DROP TABLE wf_steps; DROP TABLE wf_runs;",
    },
    Migration {
        // Effects of workflow steps (REQ-WORKFLOW-002): one durable intent/result record per
        // idempotency key, and the reconciliations opened when an outcome is unknown.
        version: 21,
        up: "
        CREATE TABLE wf_effects(
            run_id TEXT NOT NULL REFERENCES wf_runs(id),
            key TEXT NOT NULL,
            step TEXT NOT NULL,
            tool TEXT NOT NULL,
            arg_hash TEXT NOT NULL,
            safe INTEGER NOT NULL CHECK(safe IN (0, 1)),
            reversible INTEGER NOT NULL CHECK(reversible IN (0, 1)),
            status TEXT NOT NULL CHECK(status IN ('INTENT','DONE','UNKNOWN','COMPENSATED')),
            result TEXT,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(run_id, key));
        CREATE TABLE wf_reconciliations(
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL REFERENCES wf_runs(id),
            step TEXT NOT NULL,
            key TEXT NOT NULL,
            reason TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('OPEN','RESOLVED')),
            resolution TEXT,
            created_at INTEGER NOT NULL,
            resolved_at INTEGER);
        CREATE UNIQUE INDEX idx_wf_recon_open ON wf_reconciliations(run_id, key) WHERE state = 'OPEN';
        ",
        down: "DROP TABLE wf_reconciliations; DROP TABLE wf_effects;",
    },
    Migration {
        // Agents made from manifests (REQ-AGENTS-002): effective tools are already the intersection
        // of the request, the profile, the policy and the parent; `budget_used` includes what was
        // reserved for children; retiring an agent retires its descendants.
        version: 22,
        up: "
        CREATE TABLE agents(
            id TEXT PRIMARY KEY,
            manifest_version TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('permanent','temporary')),
            profile TEXT NOT NULL,
            objective TEXT NOT NULL,
            tools TEXT NOT NULL,
            context_scope TEXT NOT NULL,
            budget_total INTEGER NOT NULL CHECK(budget_total >= 0),
            budget_used INTEGER NOT NULL DEFAULT 0 CHECK(budget_used >= 0),
            expires_at INTEGER,
            parent TEXT REFERENCES agents(id),
            depth INTEGER NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','RETIRED')),
            created_at INTEGER NOT NULL);
        CREATE INDEX idx_agents_parent ON agents(parent);
        ",
        down: "DROP TABLE agents;",
    },
    Migration {
        // Coordination between agents (REQ-AGENTS-003): evidence is shared by reference and hash,
        // private context belongs to one agent, shared state changes only through revisioned
        // proposals applied by the core, and outcomes are recorded by the core once per task.
        version: 23,
        up: "
        CREATE TABLE agent_evidence(
            id TEXT PRIMARY KEY,
            agent_id TEXT NOT NULL REFERENCES agents(id),
            scope TEXT NOT NULL,
            ref TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            created_at INTEGER NOT NULL);
        CREATE INDEX idx_agent_evidence_scope ON agent_evidence(scope);
        CREATE TABLE agent_private(
            agent_id TEXT NOT NULL REFERENCES agents(id),
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY(agent_id, key));
        CREATE TABLE shared_state(
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            revision INTEGER NOT NULL);
        CREATE TABLE agent_proposals(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            agent_id TEXT NOT NULL REFERENCES agents(id),
            key TEXT NOT NULL,
            base_revision INTEGER,
            state TEXT NOT NULL CHECK(state IN ('APPLIED','REJECTED')),
            reason TEXT,
            created_at INTEGER NOT NULL);
        CREATE TABLE agent_outcomes(
            task TEXT NOT NULL,
            agent_id TEXT NOT NULL REFERENCES agents(id),
            passed INTEGER NOT NULL CHECK(passed IN (0, 1)),
            score INTEGER NOT NULL CHECK(score BETWEEN 0 AND 100),
            created_at INTEGER NOT NULL,
            PRIMARY KEY(task, agent_id));
        ",
        down: "DROP TABLE agent_outcomes; DROP TABLE agent_proposals; DROP TABLE shared_state; DROP TABLE agent_private; DROP TABLE agent_evidence;",
    },
    Migration {
        // Quarantine for new tools and the skills made from tools (REQ-TOOLS-SKILLS-003). A review
        // or a test only counts for the source hash it was recorded against.
        version: 24,
        up: "
        CREATE TABLE tool_candidates(
            id TEXT PRIMARY KEY,
            manifest TEXT NOT NULL,
            source_sha256 TEXT NOT NULL,
            proposed_by TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('QUARANTINED','ACTIVE','REJECTED')),
            reviewer TEXT,
            review_ok INTEGER,
            review_hash TEXT,
            test_passed INTEGER,
            test_hash TEXT,
            approved_by TEXT,
            created_at INTEGER NOT NULL,
            decided_at INTEGER);
        CREATE TABLE skills(
            id TEXT NOT NULL,
            version TEXT NOT NULL,
            steps TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('DRAFT','ACTIVE','RETIRED')),
            learned INTEGER NOT NULL CHECK(learned IN (0, 1)),
            redactions INTEGER NOT NULL DEFAULT 0,
            test_passed INTEGER,
            approved_by TEXT,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(id, version));
        ",
        down: "DROP TABLE skills; DROP TABLE tool_candidates;",
    },
    Migration {
        // Connector health: circuit breaker and rate-limit state survive a restart (REQ-INTEGRATIONS-002).
        version: 25,
        up: "
        CREATE TABLE connector_health(
            name TEXT PRIMARY KEY,
            circuit TEXT NOT NULL CHECK(circuit IN ('CLOSED','OPEN','HALF_OPEN')),
            failures INTEGER NOT NULL DEFAULT 0,
            opened_at INTEGER,
            not_before INTEGER,
            rate_hits INTEGER NOT NULL DEFAULT 0);
        ",
        down: "DROP TABLE connector_health;",
    },
    Migration {
        // Gateways (REQ-INTEGRATIONS-003): signed webhook endpoints with replay protection, and the
        // networks the owner approved for discovery, with what was found there.
        version: 26,
        up: "
        CREATE TABLE webhook_endpoints(
            id TEXT PRIMARY KEY,
            scopes TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED')),
            created_at INTEGER NOT NULL);
        CREATE TABLE webhook_seen(
            endpoint TEXT NOT NULL,
            nonce TEXT NOT NULL,
            ts INTEGER NOT NULL,
            PRIMARY KEY(endpoint, nonce));
        CREATE TABLE gw_networks(
            cidr TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            approved_by TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED')),
            created_at INTEGER NOT NULL);
        CREATE TABLE gw_devices(
            ip TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            name TEXT NOT NULL,
            seen_at INTEGER NOT NULL);
        ",
        down: "DROP TABLE gw_devices; DROP TABLE gw_networks; DROP TABLE webhook_seen; DROP TABLE webhook_endpoints;",
    },
    Migration {
        // Activated plugins survive a restart (REQ-ARCHITECTURE-003). A row is only a claim: the
        // directory is inspected again and must still match the recorded manifest digest.
        version: 27,
        up: "
        CREATE TABLE plugins(
            id TEXT PRIMARY KEY,
            version TEXT NOT NULL,
            manifest_sha256 TEXT NOT NULL,
            dir TEXT NOT NULL,
            activated_at INTEGER NOT NULL);
        ",
        down: "DROP TABLE plugins;",
    },
    Migration {
        // Memory engine (M6, REQ-MEMORY-001/002). An item is unique per scope, type and normalized
        // text; every way it was learned is a source link. History is never overwritten: validity
        // is a pair of timestamps and a state.
        version: 28,
        up: "
        CREATE TABLE mem_items(
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            scope TEXT NOT NULL,
            body TEXT NOT NULL,
            confidence INTEGER NOT NULL CHECK(confidence BETWEEN 0 AND 100),
            sensitivity INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            valid_from INTEGER NOT NULL,
            valid_to INTEGER,
            retain_until INTEGER,
            state TEXT NOT NULL DEFAULT 'current');
        CREATE INDEX idx_mem_items_scope ON mem_items(scope, kind);
        CREATE TABLE mem_sources(
            item_id TEXT NOT NULL REFERENCES mem_items(id) ON DELETE CASCADE,
            source TEXT NOT NULL,
            at INTEGER NOT NULL,
            PRIMARY KEY(item_id, source));
        ",
        down: "DROP TABLE mem_sources; DROP TABLE mem_items;",
    },
    Migration {
        // Facts about one subject (REQ-MEMORY-002): a key groups the versions of a statement, a
        // newer one points at what it replaced, and a state says whether it is current, one of
        // several unresolved alternatives, or history.
        version: 29,
        up: "
        ALTER TABLE mem_items ADD COLUMN subject TEXT;
        ALTER TABLE mem_items ADD COLUMN supersedes TEXT;
        CREATE INDEX idx_mem_items_subject ON mem_items(scope, subject);
        ",
        down: "
        DROP INDEX idx_mem_items_subject;
        ALTER TABLE mem_items DROP COLUMN supersedes;
        ALTER TABLE mem_items DROP COLUMN subject;
        ",
    },
    Migration {
        // Retrieval (REQ-MEMORY-003). `mem_terms` and `mem_vec` are derived indexes: they can be
        // dropped and rebuilt from `mem_items`, and a deleted item leaves nothing in them.
        version: 30,
        up: "
        CREATE TABLE mem_terms(
            term TEXT NOT NULL,
            item_id TEXT NOT NULL REFERENCES mem_items(id) ON DELETE CASCADE,
            PRIMARY KEY(term, item_id));
        CREATE INDEX idx_mem_terms_item ON mem_terms(item_id);
        CREATE TABLE mem_vec(
            item_id TEXT PRIMARY KEY REFERENCES mem_items(id) ON DELETE CASCADE,
            vec BLOB NOT NULL);
        CREATE TABLE mem_links(
            src TEXT NOT NULL REFERENCES mem_items(id) ON DELETE CASCADE,
            dst TEXT NOT NULL REFERENCES mem_items(id) ON DELETE CASCADE,
            relation TEXT NOT NULL,
            at INTEGER NOT NULL,
            PRIMARY KEY(src, dst, relation));
        CREATE INDEX idx_mem_links_dst ON mem_links(dst);
        CREATE TABLE mem_shares(
            name TEXT NOT NULL,
            agent TEXT NOT NULL,
            PRIMARY KEY(name, agent));
        ",
        down: "DROP TABLE mem_shares; DROP TABLE mem_links; DROP TABLE mem_vec; DROP TABLE mem_terms;",
    },
    Migration {
        // Knowledge (REQ-KNOWLEDGE-001/002): indexed files and their chunks, a term index, a
        // versioned ontology and facts that always point at the chunk they came from.
        version: 31,
        up: "
        CREATE TABLE kn_sources(
            path TEXT PRIMARY KEY, sha256 TEXT NOT NULL, size INTEGER NOT NULL, indexed_at INTEGER NOT NULL);
        CREATE TABLE kn_chunks(
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL REFERENCES kn_sources(path) ON DELETE CASCADE,
            ord INTEGER NOT NULL, text TEXT NOT NULL);
        CREATE INDEX idx_kn_chunks_path ON kn_chunks(path);
        CREATE TABLE kn_terms(
            term TEXT NOT NULL,
            chunk_id TEXT NOT NULL REFERENCES kn_chunks(id) ON DELETE CASCADE,
            PRIMARY KEY(term, chunk_id));
        CREATE TABLE kn_ontology(version INTEGER NOT NULL, predicate TEXT NOT NULL, PRIMARY KEY(version, predicate));
        CREATE TABLE kn_facts(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            subject TEXT NOT NULL, predicate TEXT NOT NULL, object TEXT NOT NULL,
            valid_from INTEGER NOT NULL, valid_to INTEGER,
            confidence INTEGER NOT NULL CHECK(confidence BETWEEN 0 AND 100),
            source_chunk TEXT NOT NULL REFERENCES kn_chunks(id) ON DELETE CASCADE,
            ontology_version INTEGER NOT NULL);
        CREATE INDEX idx_kn_facts_subject ON kn_facts(subject, predicate);
        ",
        down: "DROP TABLE kn_facts; DROP TABLE kn_ontology; DROP TABLE kn_terms; DROP TABLE kn_chunks; DROP TABLE kn_sources;",
    },
    Migration {
        // Governance (REQ-AUTONOMY-001/003): the four autonomy ceilings, the emergency state, and a
        // hash-chained audit log that can be verified end to end.
        version: 32,
        up: "
        CREATE TABLE gov_policy(layer TEXT NOT NULL, subject TEXT NOT NULL, level INTEGER NOT NULL, PRIMARY KEY(layer, subject));
        CREATE TABLE gov_state(id INTEGER PRIMARY KEY CHECK(id = 1), safe_mode INTEGER NOT NULL, reason TEXT, since INTEGER);
        INSERT INTO gov_state(id, safe_mode) VALUES (1, 0);
        CREATE TABLE gov_audit(
            seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, actor TEXT NOT NULL,
            event TEXT NOT NULL, detail TEXT NOT NULL, prev_hash TEXT NOT NULL, hash TEXT NOT NULL);
        ",
        down: "DROP TABLE gov_audit; DROP TABLE gov_state; DROP TABLE gov_policy;",
    },
    Migration {
        // Learning (REQ-LEARNING-001/002/003): consent, versioned datasets with a content hash,
        // recorded evaluations, and strategy versions that are candidates until approved.
        version: 33,
        up: "
        CREATE TABLE learn_consent(scope TEXT PRIMARY KEY, granted INTEGER NOT NULL, at INTEGER NOT NULL);
        CREATE TABLE learn_datasets(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, version INTEGER NOT NULL, sha256 TEXT NOT NULL,
            cases TEXT NOT NULL, created_at INTEGER NOT NULL, UNIQUE(name, version));
        CREATE TABLE learn_evals(
            id TEXT PRIMARY KEY, strategy TEXT NOT NULL, version INTEGER NOT NULL, dataset_sha TEXT NOT NULL,
            split TEXT NOT NULL, config TEXT NOT NULL, config_sha TEXT NOT NULL, passed INTEGER NOT NULL, total INTEGER NOT NULL,
            regressions INTEGER NOT NULL, baseline INTEGER, at INTEGER NOT NULL);
        CREATE TABLE learn_strategies(
            name TEXT NOT NULL, version INTEGER NOT NULL, kind TEXT NOT NULL, config TEXT NOT NULL,
            proposer TEXT NOT NULL, state TEXT NOT NULL, tested_eval TEXT, approved_by TEXT, activated_at INTEGER,
            PRIMARY KEY(name, version));
        CREATE TABLE learn_active(name TEXT PRIMARY KEY, version INTEGER NOT NULL);
        ",
        down: "DROP TABLE learn_active; DROP TABLE learn_strategies; DROP TABLE learn_evals; DROP TABLE learn_datasets; DROP TABLE learn_consent;",
    },
    Migration {
        // Connected devices (REQ-DEVICES-001): the registry and the one-use connection challenges.
        version: 34,
        up: "
        CREATE TABLE dev_devices(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, public_key TEXT NOT NULL, capabilities TEXT NOT NULL,
            state TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
            approved_at INTEGER, revoked_at INTEGER);
        CREATE TABLE dev_challenges(nonce TEXT PRIMARY KEY, device_id TEXT NOT NULL, issued_at INTEGER NOT NULL);
        ",
        down: "DROP TABLE dev_challenges; DROP TABLE dev_devices;",
    },
    Migration {
        // Device sync (REQ-DEVICES-002): authoritative items with revisions, a cursor-ordered log and
        // the cursor each device has acknowledged.
        version: 35,
        up: "
        CREATE TABLE dev_sync(key TEXT PRIMARY KEY, rev INTEGER NOT NULL, value TEXT NOT NULL);
        CREATE TABLE dev_sync_log(
            cursor INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL, rev INTEGER NOT NULL,
            value TEXT NOT NULL, device TEXT NOT NULL, at INTEGER NOT NULL);
        CREATE TABLE dev_cursors(device_id TEXT PRIMARY KEY, cursor INTEGER NOT NULL);
        ",
        down: "DROP TABLE dev_cursors; DROP TABLE dev_sync_log; DROP TABLE dev_sync;",
    },
    Migration {
        // Device delegation (REQ-DEVICES-003): bounded grants and the signed results they produced.
        version: 36,
        up: "
        CREATE TABLE dev_grants(
            id TEXT PRIMARY KEY, device_id TEXT NOT NULL, capability TEXT NOT NULL, scope TEXT NOT NULL,
            issued_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, max_uses INTEGER NOT NULL, uses INTEGER NOT NULL);
        CREATE TABLE dev_results(
            id INTEGER PRIMARY KEY AUTOINCREMENT, grant_id TEXT NOT NULL, at INTEGER NOT NULL,
            output TEXT NOT NULL, signature TEXT NOT NULL);
        ",
        down: "DROP TABLE dev_results; DROP TABLE dev_grants;",
    },
    Migration {
        // Free-credit quotas (owner decision D2): ceilings in requests and tokens per window for a
        // provider used on free credits only, and a ledger of counts (never text).
        version: 37,
        up: "
        CREATE TABLE gw_free_quota(
            provider TEXT NOT NULL, window TEXT NOT NULL CHECK(window IN ('day','month')),
            max_requests INTEGER NOT NULL CHECK(max_requests >= 0), max_tokens INTEGER NOT NULL CHECK(max_tokens >= 0),
            PRIMARY KEY(provider, window));
        CREATE TABLE gw_free_ledger(
            id INTEGER PRIMARY KEY AUTOINCREMENT, provider TEXT NOT NULL, model TEXT NOT NULL, agent TEXT NOT NULL,
            task_id TEXT NOT NULL, at INTEGER NOT NULL, est_tokens INTEGER NOT NULL,
            input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('RESERVED','RECONCILED','RELEASED')), expires_at INTEGER NOT NULL);
        CREATE INDEX idx_gw_free_ledger ON gw_free_ledger(provider, at);
        ",
        down: "DROP TABLE gw_free_ledger; DROP TABLE gw_free_quota;",
    },
    Migration {
        // Audit of tool calls made through the daemon: who, which tool, what target and how it
        // ended. Never the tool's result.
        version: 38,
        up: "
        CREATE TABLE tool_audit(
            id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, actor TEXT NOT NULL, tool TEXT NOT NULL,
            target TEXT NOT NULL, outcome TEXT NOT NULL CHECK(outcome IN ('allowed','refused','failed')), code TEXT NOT NULL);
        CREATE INDEX idx_tool_audit_at ON tool_audit(at);
        ",
        down: "DROP TABLE tool_audit;",
    },
    Migration {
        // What each step of a workflow run calls: the tool and its arguments, kept with the run so
        // an unfinished run can be finished after a restart.
        version: 39,
        up: "
        CREATE TABLE wf_defs(
            run_id TEXT NOT NULL, name TEXT NOT NULL, tool TEXT NOT NULL, args TEXT NOT NULL,
            PRIMARY KEY(run_id, name));
        ",
        down: "DROP TABLE wf_defs;",
    },
    Migration {
        // What learning keeps once the owner allows it: the outcome of a task or a tool call, with a
        // fixed-vocabulary label and no text, path or content. Marks say where collection starts, so
        // nothing from before the permission is ever read.
        version: 40,
        up: "
        CREATE TABLE learn_outcomes(
            id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL,
            source TEXT NOT NULL CHECK(source IN ('task','tool')), label TEXT NOT NULL, outcome TEXT NOT NULL);
        CREATE INDEX idx_learn_outcomes_at ON learn_outcomes(at);
        CREATE TABLE learn_seen(task_id TEXT PRIMARY KEY);
        CREATE TABLE learn_mark(source TEXT PRIMARY KEY, last_id INTEGER NOT NULL);
        ",
        down: "DROP TABLE learn_mark; DROP TABLE learn_seen; DROP TABLE learn_outcomes;",
    },
    Migration {
        // The folders the owner allowed the files tool to use (ADR-035), added through an approval.
        version: 41,
        up: "CREATE TABLE tool_roots(path TEXT PRIMARY KEY, added_at INTEGER NOT NULL);",
        down: "DROP TABLE tool_roots;",
    },
    Migration {
        // Folders whose tool results the owner allowed to be sent to the cloud model (ADR-037).
        version: 42,
        up: "CREATE TABLE folder_cloud(path TEXT PRIMARY KEY, allowed_at INTEGER NOT NULL);",
        down: "DROP TABLE folder_cloud;",
    },
    Migration {
        // Hosts whose pages an agent may read without asking, in a run that has seen nothing local (ADR-038).
        version: 43,
        up: "CREATE TABLE web_hosts(host TEXT PRIMARY KEY, added_at INTEGER NOT NULL);",
        down: "DROP TABLE web_hosts;",
    },
    Migration {
        // Whether text read from the owner's windows may be shown to the cloud model (ADR-039). Off by default.
        version: 44,
        up: "CREATE TABLE ui_settings(id INTEGER PRIMARY KEY CHECK(id = 1), on_ INTEGER NOT NULL DEFAULT 0 CHECK(on_ IN (0, 1))); INSERT INTO ui_settings(id) VALUES (1);",
        down: "DROP TABLE ui_settings;",
    },
    Migration {
        // Programs the owner never wants an agent to look at or act on, on top of the built-in list (ADR-039).
        version: 45,
        up: "CREATE TABLE ui_denied(program TEXT PRIMARY KEY, added_at INTEGER NOT NULL);",
        down: "DROP TABLE ui_denied;",
    },
    Migration {
        // Whether the owner's memory may be shown to the cloud model while an agent works (slice 10-1). Off by default.
        version: 46,
        up: "CREATE TABLE memory_settings(id INTEGER PRIMARY KEY CHECK(id = 1), on_ INTEGER NOT NULL DEFAULT 0 CHECK(on_ IN (0, 1))); INSERT INTO memory_settings(id) VALUES (1);",
        down: "DROP TABLE memory_settings;",
    },
    Migration {
        // Whether the owner's calendar events may be shown to the cloud model while an agent works (ADR-043). Off by default.
        version: 47,
        up: "CREATE TABLE calendar_settings(id INTEGER PRIMARY KEY CHECK(id = 1), on_ INTEGER NOT NULL DEFAULT 0 CHECK(on_ IN (0, 1))); INSERT INTO calendar_settings(id) VALUES (1);",
        down: "DROP TABLE calendar_settings;",
    },
    Migration {
        // Reminders the owner approved an agent to set (ADR-043). Local only; shown in the app.
        version: 48,
        up: "CREATE TABLE reminders(id TEXT PRIMARY KEY, due_at INTEGER NOT NULL, text TEXT NOT NULL, created_at INTEGER NOT NULL, done INTEGER NOT NULL DEFAULT 0 CHECK(done IN (0, 1)));",
        down: "DROP TABLE reminders;",
    },
    Migration {
        // Whether mail text may be shown to the cloud model while an agent works (ADR-043). Off by default.
        version: 49,
        up: "CREATE TABLE mail_settings(id INTEGER PRIMARY KEY CHECK(id = 1), on_ INTEGER NOT NULL DEFAULT 0 CHECK(on_ IN (0, 1))); INSERT INTO mail_settings(id) VALUES (1);",
        down: "DROP TABLE mail_settings;",
    },
    Migration {
        // Dot's inbox (ADR-044): notes the assistant leaves for the owner. Text only; no action is stored.
        version: 50,
        up: "CREATE TABLE dot_inbox(id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL, sources TEXT NOT NULL, dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0, 1)));",
        down: "DROP TABLE dot_inbox;",
    },
    Migration {
        // A due reminder is announced in the Dot inbox once (ADR-044, slice 2).
        version: 51,
        up: "ALTER TABLE reminders ADD COLUMN announced INTEGER NOT NULL DEFAULT 0 CHECK(announced IN (0, 1));",
        down: "ALTER TABLE reminders DROP COLUMN announced;",
    },
    Migration {
        // One row per Dot pass that started, to keep to the daily limit (ADR-044, slice 3).
        version: 52,
        up: "CREATE TABLE dot_passes(id TEXT PRIMARY KEY, started_at INTEGER NOT NULL);",
        down: "DROP TABLE dot_passes;",
    },
    Migration {
        // A note may carry one proposed action (ADR-044, slice 4b): the checked tool and arguments, and the exact
        // words the owner will be shown. Nothing runs until the owner presses the button and approves.
        version: 53,
        up: "ALTER TABLE dot_inbox ADD COLUMN action TEXT; ALTER TABLE dot_inbox ADD COLUMN proposal TEXT;",
        down: "ALTER TABLE dot_inbox DROP COLUMN proposal; ALTER TABLE dot_inbox DROP COLUMN action;",
    },
    Migration {
        // The name the owner gave the assistant in the inbox (ADR-044, slice 5). Presentation only.
        version: 54,
        up: "CREATE TABLE dot_settings(id INTEGER PRIMARY KEY CHECK (id = 1), name TEXT NOT NULL); INSERT INTO dot_settings(id, name) VALUES (1, 'Dot');",
        down: "DROP TABLE dot_settings;",
    },
    Migration {
        // The owner's switch for safe actions the assistant may take by itself (ADR-045). Off by default.
        version: 55,
        up: "ALTER TABLE dot_settings ADD COLUMN autonomy INTEGER NOT NULL DEFAULT 0;",
        down: "ALTER TABLE dot_settings DROP COLUMN autonomy;",
    },
    Migration {
        // The monthly budget the owner compares the AI analytics with, in USD micros (0 = none). It limits nothing.
        version: 56,
        up: "CREATE TABLE analytics_settings(id INTEGER PRIMARY KEY CHECK (id = 1), monthly_budget_micros INTEGER NOT NULL DEFAULT 0 CHECK (monthly_budget_micros >= 0)); INSERT INTO analytics_settings(id) VALUES (1);",
        down: "DROP TABLE analytics_settings;",
    },
    Migration {
        // Live facts for the model (ADR-048): off by default; the place is rounded to one decimal before it is stored.
        version: 57,
        up: "CREATE TABLE realtime_settings(id INTEGER PRIMARY KEY CHECK (id = 1), on_ INTEGER NOT NULL DEFAULT 0 CHECK (on_ IN (0, 1)), lat REAL, lon REAL, label TEXT NOT NULL DEFAULT '', tz_min INTEGER NOT NULL DEFAULT 0); INSERT INTO realtime_settings(id) VALUES (1);",
        down: "DROP TABLE realtime_settings;",
    },
];

pub fn current_version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations(version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);")?;
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )
}

/// Migrate up or down to `target` using the built-in list.
pub fn migrate_to(conn: &mut Connection, target: u32) -> Result<(), JarvisError> {
    migrate_with(conn, target, MIGRATIONS)
}

pub fn migrate_with(
    conn: &mut Connection,
    target: u32,
    list: &[Migration],
) -> Result<(), JarvisError> {
    let cur = current_version(conn).map_err(|e| db_err(&e))?;
    if cur > LATEST.max(list.iter().map(|m| m.version).max().unwrap_or(0)) {
        return Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "database is newer than this build; refusing to open",
        ));
    }
    if target > cur {
        for m in list
            .iter()
            .filter(|m| m.version > cur && m.version <= target)
        {
            step(conn, m, true)?;
        }
    } else {
        for m in list
            .iter()
            .rev()
            .filter(|m| m.version <= cur && m.version > target)
        {
            step(conn, m, false)?;
        }
    }
    Ok(())
}

fn step(conn: &mut Connection, m: &Migration, up: bool) -> Result<(), JarvisError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| db_err(&e))?;
    tx.execute_batch(if up { m.up } else { m.down })
        .map_err(|e| db_err(&e))?;
    if up {
        tx.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES (?1, ?2)",
            (m.version, jarvis_contracts::now_unix_ms()),
        )
    } else {
        tx.execute(
            "DELETE FROM schema_migrations WHERE version = ?1",
            [m.version],
        )
    }
    .map_err(|e| db_err(&e))?;
    // A migration must not break referential integrity.
    let bad: i64 = tx
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .map_err(|e| db_err(&e))?;
    if bad != 0 {
        return Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "migration would violate foreign keys",
        ));
    }
    tx.commit().map_err(|e| db_err(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{is_consistent, tests::tmpdb, Store};

    fn count(c: &Connection, t: &str) -> i64 {
        c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    }

    /// Fixture at v1 with referenced rows, closed and checkpointed so the file is self-contained.
    fn v1_fixture(tag: &str) -> std::path::PathBuf {
        let path = tmpdb(tag);
        let mut c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")
            .unwrap();
        migrate_to(&mut c, 1).unwrap();
        c.execute("INSERT INTO sessions VALUES ('s1','owner',1)", [])
            .unwrap();
        c.execute("INSERT INTO tasks VALUES ('t1','s1','QUEUED',1,10)", [])
            .unwrap();
        c.execute("INSERT INTO tasks VALUES ('t2','s1','DONE',3,20)", [])
            .unwrap();
        c.execute(
            "INSERT INTO memories VALUES ('m1','fact','test',1,NULL)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO memories VALUES ('m2','fact','test',1,NULL)",
            [],
        )
        .unwrap();
        c.execute("INSERT INTO edges VALUES ('m1','m2','relates')", [])
            .unwrap();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        path
    }

    #[test]
    fn test_data_002_migration_on_copied_fixture_preserves_references_and_rolls_back() {
        let src = v1_fixture("mig-src");
        let copy = src.with_file_name("copy.db");
        std::fs::copy(&src, &copy).unwrap(); // migrate a copy, never the original
        let mut c = Connection::open(&copy).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        assert_eq!(current_version(&c).unwrap(), 1);
        migrate_to(&mut c, 2).unwrap();
        assert_eq!(current_version(&c).unwrap(), 2);
        assert_eq!(
            (
                count(&c, "sessions"),
                count(&c, "tasks"),
                count(&c, "edges")
            ),
            (1, 2, 1)
        );
        assert!(is_consistent(&c).unwrap());
        let rev: i64 = c
            .query_row("SELECT revision FROM tasks WHERE id='t2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rev, 3);
        // New column is usable and unique per session.
        c.execute("UPDATE tasks SET idempotency_key='k' WHERE id='t1'", [])
            .unwrap();
        assert!(c
            .execute("UPDATE tasks SET idempotency_key='k' WHERE id='t2'", [])
            .is_err());
        c.execute("UPDATE tasks SET idempotency_key=NULL WHERE id='t1'", [])
            .unwrap();
        // Rollback path.
        migrate_to(&mut c, 1).unwrap();
        assert_eq!(current_version(&c).unwrap(), 1);
        assert_eq!(count(&c, "tasks"), 2);
        assert!(is_consistent(&c).unwrap());
        // Original untouched.
        let o = Connection::open(&src).unwrap();
        assert_eq!(current_version(&o).unwrap(), 1);
    }

    #[test]
    fn test_data_002_every_migration_rolls_back_to_an_empty_schema_and_forward_again() {
        let path = tmpdb("mig-all");
        let mut c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        migrate_to(&mut c, LATEST).unwrap();
        for v in (0..LATEST).rev() {
            migrate_to(&mut c, v).unwrap();
            assert_eq!(current_version(&c).unwrap(), v);
        }
        let tables: i64 = c
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name != 'schema_migrations'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            tables, 0,
            "down migrations must remove everything they created"
        );
        migrate_to(&mut c, LATEST).unwrap();
        assert!(is_consistent(&c).unwrap());
    }

    #[test]
    fn test_data_002_failed_migration_is_atomic() {
        let path = v1_fixture("mig-fail");
        let mut c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        static BAD: &[Migration] = &[Migration {
            version: 2,
            up: "ALTER TABLE tasks ADD COLUMN x TEXT; THIS IS NOT SQL;",
            down: "",
        }];
        assert!(migrate_with(&mut c, 2, BAD).is_err());
        assert_eq!(current_version(&c).unwrap(), 1);
        let cols: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name='x'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cols, 0, "partial DDL must be rolled back");
        assert_eq!(count(&c, "tasks"), 2);
    }

    #[test]
    fn test_data_002_newer_database_is_refused() {
        let path = v1_fixture("mig-newer");
        let c = Connection::open(&path).unwrap();
        c.execute("INSERT INTO schema_migrations VALUES (99, 1)", [])
            .unwrap();
        drop(c);
        assert!(Store::open(&path).is_err());
    }

    #[test]
    fn test_data_002_restore_from_backup() {
        let s = Store::open(&tmpdb("restore")).unwrap();
        let sess = s.create_session("owner").unwrap();
        for i in 0..5 {
            s.create_task(&sess, i).unwrap();
        }
        let snap = s.path().with_file_name("snapshot.db");
        s.backup_to(&snap).unwrap();
        assert!(
            s.backup_to(&snap).is_err(),
            "never overwrite a restore point"
        );
        // Damage live data, then restore by opening the snapshot as a fresh profile.
        s.write(|tx| tx.execute("DELETE FROM tasks", [])).unwrap();
        let restored = s.path().with_file_name("restored.db");
        std::fs::copy(&snap, &restored).unwrap();
        let r = Store::open(&restored).unwrap();
        let n: i64 = r
            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(n, 5);
        assert!(r.read(is_consistent).unwrap());
    }
}
