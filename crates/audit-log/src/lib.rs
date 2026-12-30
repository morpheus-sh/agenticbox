//! Persistent, tamper-evident audit logging for AgenticBox.
//!
//! Every policy decision is recorded as an `AuditEntry` in an append-only JSONL
//! file: sequential, chain-hashed (SHA-256), timestamped — the "Accountability"
//! pillar a CISO can trust.

use chrono::{DateTime, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

/// Default maximum size for a single audit log file before rotation (10 MB).
pub const DEFAULT_MAX_LOG_SIZE: u64 = 10 * 1024 * 1024;
/// Default maximum age of an audit log file before rotation (30 days).
pub const DEFAULT_MAX_LOG_AGE_DAYS: u64 = 30;
/// Default number of rotated log files to keep.
pub const DEFAULT_MAX_LOG_FILES: usize = 5;

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("audit log I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("audit log serialization error: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("audit log chain broken at entry {seq}: expected prev_hash {expected}, got {actual}")]
    ChainBroken {
        seq: u64,
        expected: String,
        actual: String,
    },
    #[error(
        "audit log tail is corrupt (unparseable last line, likely a partial write from a crash): {line}"
    )]
    CorruptTail {
        /// Prefix of the corrupt line (for diagnostics; may be truncated)
        line: String,
    },
    /// A malformed line mid-file (not a trailing partial): real corruption.
    #[error("audit log corrupt at line {line_no}: {detail}")]
    CorruptLine { line_no: usize, detail: String },
}

/// Policy-decision outcome — self-contained (no policy-engine dependency).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Allow,
    Deny(String),
}

impl Decision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow)
    }

    pub fn is_denied(&self) -> bool {
        matches!(self, Decision::Deny(_))
    }

    pub fn reason(&self) -> &str {
        match self {
            Decision::Allow => "within permissions",
            Decision::Deny(r) => r,
        }
    }
}

/// A single audit entry — one policy decision for one agent action.
///
/// Append-only + chain-hashed (`prev_hash` = previous `self_hash`, first `"genesis"`);
/// tampering breaks the chain for all subsequent entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Sequential entry number (1-based, monotonically increasing)
    pub seq: u64,
    /// ISO 8601 timestamp
    pub timestamp: DateTime<Utc>,
    /// Session ID (links to the agent session that triggered this decision)
    pub session_id: Uuid,
    /// Agent name (human-readable, from the manifest)
    pub agent_name: String,
    /// Optional persistent agent identity UUID; survives across sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_id: Option<Uuid>,
    /// Action type (e.g. "fs:read", "network:outbound", "terminal:exec")
    pub action: String,
    /// Resource being accessed (e.g. file path, URL, command string)
    pub resource: String,
    /// The policy decision
    pub decision: Decision,
    /// SHA-256 of the previous entry's `self_hash`; `"genesis"` for the first entry.
    /// First entry of a *rotated* file: `CHAIN:<hash>` = the rotated file's last `self_hash`.
    pub prev_hash: String,
    /// SHA-256 hash of this entry's canonical JSON (computed after all other fields)
    pub self_hash: String,
}

impl AuditEntry {
    /// SHA-256 of this entry's canonical JSON (excluding `self_hash`).
    fn compute_hash(&self) -> String {
        use std::collections::BTreeMap;
        // Use a BTreeMap for canonical key ordering
        let mut map = BTreeMap::new();
        map.insert("seq", serde_json::Value::from(self.seq));
        map.insert(
            "timestamp",
            serde_json::Value::from(self.timestamp.to_rfc3339()),
        );
        map.insert(
            "session_id",
            serde_json::Value::from(self.session_id.to_string()),
        );
        map.insert(
            "agent_name",
            serde_json::Value::from(self.agent_name.as_str()),
        );
        if let Some(ref id) = self.identity_id {
            map.insert("identity_id", serde_json::Value::from(id.to_string()));
        }
        map.insert("action", serde_json::Value::from(self.action.as_str()));
        map.insert("resource", serde_json::Value::from(self.resource.as_str()));
        map.insert("decision", serde_json::to_value(&self.decision).unwrap());
        map.insert(
            "prev_hash",
            serde_json::Value::from(self.prev_hash.as_str()),
        );
        let canonical = serde_json::to_string(&map).unwrap_or_default();
        sha256_hex(&canonical)
    }
}

/// SHA-256 hex digest of `input` (lowercase, 64 chars).
fn sha256_hex(input: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

/// The persistent audit logger: appends entries to a JSONL file, one complete JSON
/// object per line, append-only; the chain hash makes tampering detectable.
///
/// Rotation is automatic: past the configured size/age the file becomes
/// `<path>.rotated.<N>`, a fresh file starts, old rotations are pruned.
pub struct AuditLogger {
    /// Path to the JSONL audit log file
    path: PathBuf,
    /// The hash of the most recently written entry (for chaining)
    last_hash: String,
    /// The sequence number for the next entry
    next_seq: u64,
    /// Rotation configuration (defaults: 10 MB, 30 days, 5 files)
    rotation: RotationConfig,
    /// Chain tip of the rotated file: set by `rotate_locked`, consumed by the first
    /// `log()` on the fresh file (`CHAIN:<hash>` prev_hash) so the boundary is tamper-evident.
    pending_chain_link: Option<String>,
}

/// Default audit log location: `~/.local/share/agenticbox/audit.log` or
/// `~/.agenticbox/audit.log` (Linux/macOS), `%LOCALAPPDATA%\agenticbox\audit.log` (Windows).
pub fn default_audit_log_path() -> PathBuf {
    if let Some(data_dir) = dirs::data_local_dir() {
        data_dir.join("agenticbox").join("audit.log")
    } else if let Some(home) = dirs::home_dir() {
        home.join(".agenticbox").join("audit.log")
    } else {
        PathBuf::from("audit.log")
    }
}

impl AuditLogger {
    /// Open or create an audit log; continues the chain from the last entry.
    /// Default rotation: 10 MB, 30 days, 5 files.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AuditError> {
        Self::open_with_rotation(path, RotationConfig::default())
    }

    /// Open or create an audit log with custom rotation configuration.
    pub fn open_with_rotation(
        path: impl AsRef<Path>,
        rotation: RotationConfig,
    ) -> Result<Self, AuditError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let (last_hash, next_seq) = if path.exists() {
            read_chain_tail(&path)?
        } else {
            ("genesis".to_string(), 1u64)
        };

        Ok(AuditLogger {
            path,
            last_hash,
            next_seq,
            rotation,
            pending_chain_link: None,
        })
    }

    /// Open the audit log at the default location.
    pub fn default_log() -> Result<Self, AuditError> {
        Self::open(default_audit_log_path())
    }

    /// Create an audit entry and append it to the log file.
    ///
    /// Concurrency-safe: exclusive lock, re-read the chain tail from disk, compute the
    /// link, append, release — concurrent `agenticbox run` processes can't corrupt it.
    /// Rotates first if the file exceeds the configured limits.
    pub fn log(
        &mut self,
        session_id: Uuid,
        agent_name: &str,
        action: &str,
        resource: &str,
        decision: Decision,
        identity_id: Option<Uuid>,
    ) -> Result<AuditEntry, AuditError> {
        use std::io::{Read, Seek, SeekFrom};

        // Rotation happens AFTER the lock — before it would race a concurrent writer into
        // the renamed file. If rotation is needed, unlock, rotate, reopen.
        let mut content = String::new();
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&self.path)?;
        file.lock_exclusive()?;

        if self.should_rotate() {
            // Renaming requires releasing the lock (Windows can't rename an open, locked file):
            // unlock → rename → read the chain tip from the RENAMED file → prune → reopen the
            // fresh path. An overlapping second writer rotates its own copy.
            let _ = file.unlock();
            drop(file);
            self.rotate_locked()?;
            file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&self.path)?;
            file.lock_exclusive()?;
            // Fresh file: `last_entry` is None; link comes from `pending_chain_link`; no second rotation possible.
        } else {
            // Re-read the chain tail from the same locked handle (a second handle is blocked on Windows).
            file.seek(SeekFrom::Start(0))?;
            file.read_to_string(&mut content)?;
        }
        let last_line = content
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .map(|l| l.to_string());
        let last_entry = match &last_line {
            Some(line) => match serde_json::from_str::<AuditEntry>(line) {
                Ok(entry) => Some(entry),
                // A trailing partial line is a crash artifact: continue the chain from the last VALID
                // entry (genesis if none) — refusing to append would wedge the logger.
                Err(_) => {
                    let valid: Vec<&str> = content
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .filter(|l| serde_json::from_str::<AuditEntry>(l).is_ok())
                        .collect();
                    match valid.last() {
                        Some(l) => serde_json::from_str::<AuditEntry>(l).ok(),
                        None => None,
                    }
                }
            },
            None => None,
        };

        let (prev_hash, seq) = match last_entry {
            Some(ref entry) => (entry.self_hash.clone(), entry.seq + 1),
            None => match self.pending_chain_link.take() {
                // First entry after rotation: link to the rotated file's chain tip (tamper-evident boundary).
                Some(link) => (format!("CHAIN:{}", link), 1u64),
                None => ("genesis".to_string(), 1u64),
            },
        };

        let entry = AuditEntry {
            seq,
            timestamp: Utc::now(),
            session_id,
            agent_name: agent_name.to_string(),
            identity_id,
            action: action.to_string(),
            resource: resource.to_string(),
            decision,
            prev_hash: prev_hash.clone(),
            self_hash: String::new(), // placeholder, computed below
        };

        let self_hash = entry.compute_hash();
        let entry = AuditEntry { self_hash, ..entry };

        // Seek to end before writing: read-write mode, not append mode.
        file.seek(SeekFrom::End(0))?;
        // Truncate a crash-left partial line so the new entry isn't glued onto it.
        if !content.is_empty() && !content.ends_with('\n') {
            let truncate_to = content.rfind('\n').map_or(0, |pos| pos + 1);
            file.set_len(truncate_to as u64)?;
            file.seek(SeekFrom::Start(truncate_to as u64))?;
        }
        let line = serde_json::to_string(&entry)?;
        writeln!(&file, "{}", line)?;
        file.flush()?;
        // fsync BEFORE releasing the lock: flush() on a raw File is a no-op; a crash can leave a partial line.
        file.sync_data()?;

        let _ = file.unlock();

        self.last_hash = entry.self_hash.clone();
        self.next_seq = seq + 1;

        tracing::info!(
            seq = entry.seq,
            action = %entry.action,
            resource = %entry.resource,
            decision = ?entry.decision,
            "Audit entry logged"
        );

        Ok(entry)
    }

    /// Convenience: log an Allow decision.
    pub fn log_allow(
        &mut self,
        session_id: Uuid,
        agent_name: &str,
        action: &str,
        resource: &str,
    ) -> Result<AuditEntry, AuditError> {
        self.log(
            session_id,
            agent_name,
            action,
            resource,
            Decision::Allow,
            None,
        )
    }

    /// Convenience: log an Allow decision with identity attribution.
    pub fn log_allow_with_identity(
        &mut self,
        session_id: Uuid,
        agent_name: &str,
        action: &str,
        resource: &str,
        identity_id: Option<Uuid>,
    ) -> Result<AuditEntry, AuditError> {
        self.log(
            session_id,
            agent_name,
            action,
            resource,
            Decision::Allow,
            identity_id,
        )
    }

    /// Convenience: log a Deny decision with a reason.
    pub fn log_deny(
        &mut self,
        session_id: Uuid,
        agent_name: &str,
        action: &str,
        resource: &str,
        reason: &str,
    ) -> Result<AuditEntry, AuditError> {
        self.log(
            session_id,
            agent_name,
            action,
            resource,
            Decision::Deny(reason.to_string()),
            None,
        )
    }

    /// Convenience: log a Deny decision with identity attribution.
    pub fn log_deny_with_identity(
        &mut self,
        session_id: Uuid,
        agent_name: &str,
        action: &str,
        resource: &str,
        reason: &str,
        identity_id: Option<Uuid>,
    ) -> Result<AuditEntry, AuditError> {
        self.log(
            session_id,
            agent_name,
            action,
            resource,
            Decision::Deny(reason.to_string()),
            identity_id,
        )
    }

    /// Read all entries from the log file.
    pub fn read_all(&self) -> Result<Vec<AuditEntry>, AuditError> {
        read_all_entries(&self.path)
    }

    /// Read the last N entries from the log file.
    pub fn read_recent(&self, n: usize) -> Result<Vec<AuditEntry>, AuditError> {
        let all = self.read_all()?;
        let start = all.len().saturating_sub(n);
        Ok(all[start..].to_vec())
    }

    /// Verify the entire audit chain; error describes where it broke.
    pub fn verify_chain(&self) -> Result<(), AuditError> {
        self.verify_chain_ext(None)
    }

    /// Like `verify_chain`, plus the cross-rotation link: the current file's first entry must
    /// be `CHAIN:<tip>` of the newest rotated file. `rotated_dir` = None checks only the
    /// current file (the link is validated against rotated files on disk).
    pub fn verify_chain_with_rotations(&self) -> Result<(), AuditError> {
        self.verify_chain_ext(Some(self.path.as_path()))
    }

    /// Verify the current log and, when `rotated_context` is `Some`, every rotated file.
    fn verify_chain_ext(&self, rotated_context: Option<&Path>) -> Result<(), AuditError> {
        let Some(ctx) = rotated_context else {
            return verify_current(&self.read_all()?, None);
        };
        // Verify each rotated file's chain in order. The OLDEST KEPT file is the trust root:
        // its first entry may be plain `"genesis"` or `CHAIN:<hash>` to a pruned predecessor.
        // Every LATER file must link to the previous file's tip.
        let rotated_paths = list_rotated_files_oldest_first(ctx);
        let mut prev_tip: Option<String> = None;
        for (idx, rp) in rotated_paths.iter().enumerate() {
            let entries = read_all_entries(rp)?;
            let anchor = match (idx, &prev_tip) {
                (0, _) => None,
                (_, Some(tip)) => Some(format!("CHAIN:{}", tip)),
                (_, None) => Some("genesis".to_string()),
            };
            verify_entries(&entries, anchor)?;
            prev_tip = entries_tip(&entries);
        }
        // The current file: genesis when it is the only file, else the newest rotated tip.
        let tip = if rotated_paths.is_empty() {
            None
        } else {
            match newest_rotated_tip(ctx) {
                Some(t) if !t.is_empty() => Some(t),
                _ => Some("genesis".to_string()),
            }
        };
        verify_current(&self.read_all()?, tip.as_deref())
    }

    /// Count entries by decision type (allow/deny).
    pub fn count_by_decision(&self) -> Result<DecisionCounts, AuditError> {
        let entries = self.read_all()?;
        let mut counts = DecisionCounts::default();
        for entry in &entries {
            if entry.decision.is_allowed() {
                counts.allowed += 1;
            } else {
                counts.denied += 1;
            }
        }
        counts.total = entries.len() as u64;
        Ok(counts)
    }

    /// Filter entries by agent name.
    pub fn filter_by_agent(&self, agent_name: &str) -> Result<Vec<AuditEntry>, AuditError> {
        let entries = self.read_all()?;
        Ok(entries
            .into_iter()
            .filter(|e| e.agent_name == agent_name)
            .collect())
    }

    /// The path to the audit log file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the current log file should be rotated (size/age limits).
    fn should_rotate(&self) -> bool {
        should_rotate_at(&self.path, &self.rotation)
    }

    /// Rotate the log: rename to `<path>.rotated.<N>`, start fresh, prune beyond `max_files`
    /// (oldest first). Call only while holding the exclusive lock — renaming outside it
    /// races concurrent writers.
    fn rotate(&mut self) -> Result<(), AuditError> {
        self.rotate_locked()
    }

    /// Lock-held rotation (see `rotate`). Records the rotated file's chain tip as
    /// `CHAIN:<hash>` on the new file's first entry, so deleting/reordering/swapping
    /// rotated files is detectable.
    fn rotate_locked(&mut self) -> Result<(), AuditError> {
        if !self.path.exists() {
            return Ok(());
        }
        let (dir, stem, ext) = rotated_parts(&self.path);
        // Capture the chain tip of the file being rotated, BEFORE the rename.
        let chain_tip = read_chain_tail(&self.path)?.0;

        let mut n = 1;
        let mut rotated_path = rotated_name(dir, &stem, &ext, n);
        while rotated_path.exists() {
            n += 1;
            rotated_path = rotated_name(dir, &stem, &ext, n);
        }
        std::fs::rename(&self.path, &rotated_path)?;
        tracing::info!(
            from = %self.path.display(),
            to = %rotated_path.display(),
            "Audit log rotated"
        );

        self.prune_rotated_files(dir, &stem, &ext)?;

        self.last_hash = "genesis".to_string();
        self.next_seq = 1;
        // Remember the rotated file's chain tip for the new file's CHAIN: link. Pruning can
        // drop that generation: fall back to the newest surviving rotated file's tip.
        self.pending_chain_link = match chain_tip.as_str() {
            "genesis" | "" => None,
            pre => match newest_rotated_tip_from(dir, &stem, &ext) {
                Some(t) if t == pre => Some(pre.to_string()),
                Some(t) if !t.is_empty() && t != "genesis" => Some(t),
                _ => None,
            },
        };
        Ok(())
    }

    /// Remove rotated files beyond `max_files`, keeping the most recent.
    fn prune_rotated_files(&self, dir: &Path, stem: &str, ext: &str) -> Result<(), AuditError> {
        // Prune by rotation NUMBER in the filename, not mtime: a restored copy bumps mtime.
        let mut rotated = list_rotations_oldest_first(dir, stem, ext)?;
        while rotated.len() > self.rotation.max_files {
            let path = rotated.remove(0);
            let _ = std::fs::remove_file(&path);
            tracing::info!(path = %path.display(), "Pruned old rotated audit log");
        }
        Ok(())
    }

    /// Manually trigger a rotation (e.g. `agenticbox audit --rotate`).
    /// Returns the number of entries in the rotated file.
    pub fn rotate_now(&mut self) -> Result<u64, AuditError> {
        let count = self.read_all()?.len() as u64;
        self.rotate()?;
        Ok(count)
    }

    /// Get the current rotation configuration.
    pub fn rotation_config(&self) -> &RotationConfig {
        &self.rotation
    }

    /// Set a new rotation configuration.
    pub fn set_rotation_config(&mut self, config: RotationConfig) {
        self.rotation = config;
    }
}

/// Summary counts of allow/deny decisions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DecisionCounts {
    pub total: u64,
    pub allowed: u64,
    pub denied: u64,
}

/// Audit log rotation configuration: when to rotate (size/age), how many to keep.
/// Transparent to callers — `AuditLogger` handles it in `log()`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RotationConfig {
    /// Maximum size in bytes before rotation triggers (default: 10 MB).
    pub max_size_bytes: u64,
    /// Maximum age in days before rotation triggers (default: 30).
    pub max_age_days: u64,
    /// Maximum number of rotated files to keep (oldest are pruned).
    pub max_files: usize,
}

impl Default for RotationConfig {
    fn default() -> Self {
        RotationConfig {
            max_size_bytes: DEFAULT_MAX_LOG_SIZE,
            max_age_days: DEFAULT_MAX_LOG_AGE_DAYS,
            max_files: DEFAULT_MAX_LOG_FILES,
        }
    }
}

/// Check one entry: chain link matches `expected_prev`; `self_hash` equals the recomputed hash.
fn verify_entry(entry: &AuditEntry, expected_prev: Option<&str>) -> Result<(), AuditError> {
    if let Some(exp) = expected_prev {
        if entry.prev_hash != exp {
            return Err(AuditError::ChainBroken {
                seq: entry.seq,
                expected: exp.to_string(),
                actual: entry.prev_hash.clone(),
            });
        }
    }
    let computed = entry.compute_hash();
    if computed != entry.self_hash {
        return Err(AuditError::ChainBroken {
            seq: entry.seq,
            expected: entry.self_hash.clone(),
            actual: computed,
        });
    }
    Ok(())
}

/// Verify a contiguous run. `anchor` constrains the FIRST entry's `prev_hash` (`None` = no
/// requirement, e.g. a pruned trust root); later entries must chain to the previous `self_hash`.
fn verify_entries(entries: &[AuditEntry], anchor: Option<String>) -> Result<(), AuditError> {
    let mut expected = anchor;
    for entry in entries {
        verify_entry(entry, expected.as_deref())?;
        expected = Some(entry.self_hash.clone());
    }
    Ok(())
}

/// The chain tip of a run of entries (last `self_hash`), if any.
fn entries_tip(entries: &[AuditEntry]) -> Option<String> {
    entries.last().map(|e| e.self_hash.clone())
}

/// Verify the CURRENT log against the rotated history. `rotated_tip` = None: plain
/// `verify_chain` (first entry `genesis`). Some(tip): first entry must be `CHAIN:<tip>`,
/// except a tip of `"genesis"` (empty rotated file) also accepts a plain `genesis` head.
fn verify_current(entries: &[AuditEntry], rotated_tip: Option<&str>) -> Result<(), AuditError> {
    match rotated_tip {
        None => verify_entries(entries, Some("genesis".to_string())),
        Some(tip) => {
            if let Some(first) = entries.first() {
                let chain_ok = match first.prev_hash.strip_prefix("CHAIN:") {
                    Some(rest) if rest == tip && tip != "genesis" => true,
                    _ => first.prev_hash == "genesis" && tip == "genesis",
                };
                if !chain_ok {
                    return Err(AuditError::ChainBroken {
                        seq: first.seq,
                        expected: format!("CHAIN:{}", tip),
                        actual: first.prev_hash.clone(),
                    });
                }
            }
            // Head already validated; the rest must chain to it.
            verify_entries(entries, None)
        }
    }
}

/// Read all entries from a JSONL file (empty vec if missing). Crash tolerance: a trailing
/// unparseable line is a partial write and is skipped; a malformed line before the end
/// is real corruption (`CorruptLine`).
fn read_all_entries(path: &Path) -> Result<Vec<AuditEntry>, AuditError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = File::open(path)?;
    let reader = BufReader::new(file);

    let mut lines: Vec<String> = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        lines.push(line);
    }

    // Only the LAST line may be a crash partial; anything earlier is corruption.
    if let Some(last) = lines.last() {
        if serde_json::from_str::<AuditEntry>(last).is_err() {
            lines.pop();
        }
    }

    let mut entries = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        match serde_json::from_str::<AuditEntry>(line) {
            Ok(entry) => entries.push(entry),
            Err(e) => {
                return Err(AuditError::CorruptLine {
                    line_no: i + 1,
                    detail: e.to_string(),
                });
            }
        }
    }

    Ok(entries)
}

/// Read the last entry's hash and the next sequence number from an existing log.
fn read_chain_tail(path: &Path) -> Result<(String, u64), AuditError> {
    let entries = read_all_entries(path)?;
    Ok(match entries.last() {
        Some(last) => (last.self_hash.clone(), last.seq + 1),
        None => ("genesis".to_string(), 1),
    })
}

/// Split a log path into `(dir, stem, ext)` for the `<dir>/<stem>.rotated.<N><ext>` scheme.
fn rotated_parts(path: &Path) -> (&Path, String, String) {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (dir, stem, ext)
}

/// The canonical filename for rotation number `n` of a log stem/extension.
fn rotated_name(dir: &Path, stem: &str, ext: &str, n: u64) -> PathBuf {
    dir.join(format!("{}.rotated.{}{}", stem, n, ext))
}

/// Read the rotation number from a `<stem>.rotated.<N><ext>` filename, if any.
fn rotated_number(name: &str, pattern: &str, ext: &str) -> Option<u64> {
    if !name.starts_with(pattern) || !name.ends_with(ext) {
        return None;
    }
    name[pattern.len()..name.len() - ext.len()].parse().ok()
}

/// All rotated files for `(stem, ext)` in `dir`, oldest rotation first — ordered by the
/// rotation NUMBER in the filename, never mtime (rewriting a file bumps mtime).
fn list_rotations_oldest_first(
    dir: &Path,
    stem: &str,
    ext: &str,
) -> Result<Vec<PathBuf>, AuditError> {
    let pattern = format!("{}.rotated.", stem);
    let mut rotated: Vec<(u64, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(num) = rotated_number(&name, &pattern, ext) {
            rotated.push((num, entry.path()));
        }
    }
    rotated.sort_by_key(|(num, _)| *num);
    Ok(rotated.into_iter().map(|(_, p)| p).collect())
}

/// Newest `*.rotated.*` sibling of `current`: its chain tip (last `self_hash`), or None.
fn newest_rotated_tip(current: &Path) -> Option<String> {
    let (dir, stem, ext) = rotated_parts(current);
    newest_rotated_tip_from(dir, &stem, &ext)
}

/// Directory-scoped variant used by `rotate_locked` and `verify_*`.
fn newest_rotated_tip_from(dir: &Path, stem: &str, ext: &str) -> Option<String> {
    list_rotations_oldest_first(dir, stem, ext)
        .ok()?
        .last()
        .and_then(|p| read_chain_tail(p).ok())
        .map(|(hash, _)| hash)
}

/// All `*.rotated.*` siblings of `current`, oldest (by rotation number) first.
fn list_rotated_files_oldest_first(current: &Path) -> Vec<PathBuf> {
    let (dir, stem, ext) = rotated_parts(current);
    list_rotations_oldest_first(dir, &stem, &ext).unwrap_or_default()
}

/// Whether the log at `path` has reached the configured size or age limit.
fn should_rotate_at(path: &Path, rotation: &RotationConfig) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if metadata.len() >= rotation.max_size_bytes {
        return true;
    }
    match metadata.modified().ok().and_then(|m| m.elapsed().ok()) {
        Some(elapsed) => elapsed.as_secs() >= rotation.max_age_days * 86400,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log_path() -> PathBuf {
        let dir = std::env::temp_dir().join("agenticbox-audit-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("audit-{}.log", Uuid::new_v4()))
    }

    fn cleanup(path: &Path) {
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn log_creates_file_and_writes_entry() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();

        let session_id = Uuid::new_v4();
        let entry = logger
            .log_allow(session_id, "test-agent", "fs:read", "/workspace/deploy.sh")
            .unwrap();

        assert_eq!(entry.seq, 1);
        assert_eq!(entry.agent_name, "test-agent");
        assert_eq!(entry.action, "fs:read");
        assert_eq!(entry.resource, "/workspace/deploy.sh");
        assert!(entry.decision.is_allowed());
        assert_eq!(entry.prev_hash, "genesis");
        assert!(!entry.self_hash.is_empty());
        assert!(path.exists());

        cleanup(&path);
    }

    #[test]
    fn log_deny_records_reason() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();

        let entry = logger
            .log_deny(
                Uuid::new_v4(),
                "test-agent",
                "network:outbound",
                "https://evil.com",
                "Domain not in allowlist",
            )
            .unwrap();

        assert!(entry.decision.is_denied());
        assert_eq!(entry.decision.reason(), "Domain not in allowlist");

        cleanup(&path);
    }

    #[test]
    fn chain_links_are_correct() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        let e1 = logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        let e2 = logger
            .log_deny(sid, "agent", "fs:write", "/b", "readonly")
            .unwrap();
        let e3 = logger
            .log_allow(sid, "agent", "network:outbound", "api.github.com")
            .unwrap();

        assert_eq!(e1.prev_hash, "genesis");
        assert_eq!(e2.prev_hash, e1.self_hash);
        assert_eq!(e3.prev_hash, e2.self_hash);
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);
        assert_eq!(e3.seq, 3);

        cleanup(&path);
    }

    #[test]
    fn verify_chain_passes_on_intact_log() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger
            .log_deny(sid, "agent", "fs:write", "/b", "denied")
            .unwrap();
        logger
            .log_allow(sid, "agent", "network:outbound", "api.github.com")
            .unwrap();

        assert!(logger.verify_chain().is_ok());

        cleanup(&path);
    }

    #[test]
    fn verify_chain_detects_tampered_entry() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();

        let entries = logger.read_all().unwrap();
        let mut tampered = entries.clone();
        tampered[0].resource = "/etc/shadow".to_string(); // changed!
        let tampered_json: Vec<String> = tampered
            .iter()
            .map(|e| serde_json::to_string(e).unwrap())
            .collect();
        std::fs::write(&path, tampered_json.join("\n") + "\n").unwrap();

        let result = logger.verify_chain();
        assert!(result.is_err());
        match result {
            Err(AuditError::ChainBroken { seq, .. }) => assert_eq!(seq, 1),
            _ => panic!("expected ChainBroken error"),
        }

        cleanup(&path);
    }

    #[test]
    fn trailing_partial_line_is_skipped_and_chain_continues() {
        let path = temp_log_path();
        cleanup(&path);
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();

        // Simulate a crash mid-writeln: append a truncated JSON line.
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            write!(f, "{{\"seq\":3,\"timestamp\":\"2026-09-02T0").unwrap();
        }

        let entries = logger.read_all().unwrap();
        assert_eq!(entries.len(), 2, "partial tail line must be skipped");

        let e3 = logger.log_allow(sid, "agent", "fs:read", "/c").unwrap();
        assert_eq!(e3.seq, 3);
        let entries = logger.read_all().unwrap();
        assert_eq!(entries.len(), 3);
        assert!(logger.verify_chain().is_ok(), "chain must still verify");

        cleanup(&path);
    }

    #[test]
    fn corrupt_middle_line_is_reported_not_swallowed() {
        let path = temp_log_path();
        cleanup(&path);
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/c").unwrap();

        // Corrupt the MIDDLE line: real corruption must surface as CorruptLine.
        let content = std::fs::read_to_string(&path).unwrap();
        let mut lines: Vec<String> = content.lines().map(String::from).collect();
        lines[1] = "{this is not json".to_string();
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();

        let result = logger.read_all();
        match result {
            Err(AuditError::CorruptLine { line_no, .. }) => assert_eq!(line_no, 2),
            other => panic!("expected CorruptLine, got {:?}", other.map(|_| ())),
        }

        cleanup(&path);
    }

    #[test]
    fn log_after_partial_tail_links_to_last_valid_entry() {
        let path = temp_log_path();
        cleanup(&path);
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        let e2 = logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();

        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            write!(f, "{{\"seq\":3,\"prev_hash\":").unwrap();
        }

        // A fresh open must link to the last VALID entry, never restart the chain.
        let mut reopened = AuditLogger::open(&path).unwrap();
        let e3 = reopened.log_allow(sid, "agent", "fs:read", "/c").unwrap();
        assert_eq!(e3.seq, 3, "seq must continue from last valid entry");
        assert_eq!(
            e3.prev_hash, e2.self_hash,
            "must link to last valid entry, not genesis"
        );

        cleanup(&path);
    }

    #[test]
    fn rotated_files_cannot_be_swapped_undetected() {
        let path = temp_log_path();
        cleanup(&path);

        let config = RotationConfig {
            max_size_bytes: 100,
            max_age_days: 365,
            max_files: 3,
        };
        let mut logger = AuditLogger::open_with_rotation(&path, config).unwrap();
        let sid = Uuid::new_v4();

        for i in 0..20 {
            logger
                .log_allow(sid, "agent", "fs:read", &format!("/data/file_{}.txt", i))
                .unwrap();
        }
        let first = logger.log_allow(sid, "agent", "fs:read", "/after").unwrap();
        assert!(first.prev_hash.starts_with("CHAIN:"));

        // Attacker swaps the rotated file: the fresh file's CHAIN: link must no longer match.
        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let rotated: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with(&format!("{}.rotated.", stem)) && n.ends_with(&ext)
            })
            .collect();
        assert!(!rotated.is_empty());
        let rotated_path = rotated[0].path();
        let original = std::fs::read_to_string(&rotated_path).unwrap();

        // Tamper inside the rotated file, leaving the fresh file untouched.
        let tampered = original.replace("/data/file_", "/data/EVIL_");
        assert_ne!(original, tampered, "tamper must change the file");
        std::fs::write(&rotated_path, &tampered).unwrap();

        let result = logger.verify_chain_with_rotations();
        assert!(
            result.is_err(),
            "swapped/tampered rotated file must be detected"
        );

        std::fs::write(&rotated_path, original).unwrap();
        let restored = logger.verify_chain_with_rotations();
        assert!(
            restored.is_ok(),
            "restored log must verify: {:?}",
            restored.unwrap_err()
        );

        cleanup(&path);
        let _ = std::fs::remove_file(&rotated_path);
    }

    #[test]
    fn verify_chain_with_rotations_passes_without_rotations() {
        let path = temp_log_path();
        cleanup(&path);
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();
        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        assert!(logger.verify_chain_with_rotations().is_ok());
        cleanup(&path);
    }

    #[test]
    fn reopen_continues_chain() {
        let path = temp_log_path();

        let mut logger1 = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();
        let _e1 = logger1.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        let e2 = logger1
            .log_deny(sid, "agent", "fs:write", "/b", "no")
            .unwrap();
        assert_eq!(e2.seq, 2);
        drop(logger1);

        let mut logger2 = AuditLogger::open(&path).unwrap();
        let e3 = logger2.log_allow(sid, "agent", "fs:read", "/c").unwrap();

        assert_eq!(e3.seq, 3);
        assert_eq!(e3.prev_hash, e2.self_hash);

        assert!(logger2.verify_chain().is_ok());

        cleanup(&path);
    }

    #[test]
    fn read_all_returns_all_entries() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "a1", "fs:read", "/1").unwrap();
        logger.log_deny(sid, "a2", "fs:write", "/2", "no").unwrap();
        logger
            .log_allow(sid, "a1", "network:outbound", "api.x.com")
            .unwrap();

        let all = logger.read_all().unwrap();
        assert_eq!(all.len(), 3);

        cleanup(&path);
    }

    #[test]
    fn read_recent_returns_last_n() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        for i in 0..10 {
            logger
                .log_allow(sid, "agent", "fs:read", &format!("/file{}", i))
                .unwrap();
        }

        let recent = logger.read_recent(3).unwrap();
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].resource, "/file7");
        assert_eq!(recent[2].resource, "/file9");

        cleanup(&path);
    }

    #[test]
    fn filter_by_agent() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "alpha", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "beta", "fs:read", "/b").unwrap();
        logger.log_allow(sid, "alpha", "fs:read", "/c").unwrap();

        let alpha = logger.filter_by_agent("alpha").unwrap();
        assert_eq!(alpha.len(), 2);
        assert!(alpha.iter().all(|e| e.agent_name == "alpha"));

        cleanup(&path);
    }

    #[test]
    fn count_by_decision() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();
        logger
            .log_deny(sid, "agent", "fs:write", "/c", "readonly")
            .unwrap();
        logger
            .log_deny(
                sid,
                "agent",
                "network:outbound",
                "evil.com",
                "not in allowlist",
            )
            .unwrap();
        logger
            .log_allow(sid, "agent", "terminal:exec", "ls")
            .unwrap();

        let counts = logger.count_by_decision().unwrap();
        assert_eq!(counts.total, 5);
        assert_eq!(counts.allowed, 3);
        assert_eq!(counts.denied, 2);

        cleanup(&path);
    }

    #[test]
    fn empty_log_verifies_ok() {
        let path = temp_log_path();
        let logger = AuditLogger::open(&path).unwrap();
        assert!(logger.verify_chain().is_ok());
        assert_eq!(logger.read_all().unwrap().len(), 0);
        let counts = logger.count_by_decision().unwrap();
        assert_eq!(counts.total, 0);
        cleanup(&path);
    }

    #[test]
    fn sha256_empty_string() {
        let hash = sha256_hex("");
        assert_eq!(
            hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex("hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn decision_helpers() {
        assert!(Decision::Allow.is_allowed());
        assert!(!Decision::Allow.is_denied());
        assert_eq!(Decision::Allow.reason(), "within permissions");

        let deny = Decision::Deny("blocked".into());
        assert!(!deny.is_allowed());
        assert!(deny.is_denied());
        assert_eq!(deny.reason(), "blocked");
    }

    #[test]
    fn audit_entry_serde_roundtrip() {
        let entry = AuditEntry {
            seq: 42,
            timestamp: Utc::now(),
            session_id: Uuid::new_v4(),
            agent_name: "test".into(),
            identity_id: None,
            action: "fs:read".into(),
            resource: "/x".into(),
            decision: Decision::Deny("test reason".into()),
            prev_hash: "abc123".into(),
            self_hash: "def456".into(),
        };
        let json = serde_json::to_string(&entry).unwrap();
        let parsed: AuditEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.seq, 42);
        assert_eq!(parsed.agent_name, "test");
        assert!(parsed.decision.is_denied());
    }

    #[test]
    fn default_audit_log_path_is_not_empty() {
        let path = default_audit_log_path();
        assert!(!path.as_os_str().is_empty());
        assert!(path.to_string_lossy().contains("audit"));
    }

    #[test]
    fn concurrent_loggers_maintain_chain_integrity() {
        use std::sync::Arc;
        use std::thread;

        let path = temp_log_path();
        cleanup(&path); // start clean

        // Threads share one file: without locking, writes interleave and the chain breaks.
        let path = Arc::new(path);
        let mut handles = Vec::new();

        for thread_id in 0..4 {
            let p = Arc::clone(&path);
            handles.push(thread::spawn(move || {
                let mut logger = AuditLogger::open(&*p).unwrap();
                let session = Uuid::new_v4();
                for i in 0..25 {
                    logger
                        .log_allow(
                            session,
                            &format!("agent-{}", thread_id),
                            "fs:read",
                            &format!("/data/{}.txt", i),
                        )
                        .unwrap();
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let logger = AuditLogger::open(&*path).unwrap();
        let entries = logger.read_all().unwrap();
        assert_eq!(entries.len(), 100, "expected 100 entries (4 threads × 25)");

        logger.verify_chain().unwrap_or_else(|e| {
            panic!("chain broken after concurrent writes: {}", e);
        });

        let seqs: Vec<u64> = entries.iter().map(|e| e.seq).collect();
        let expected: Vec<u64> = (1..=100).collect();
        assert_eq!(
            seqs, expected,
            "sequence numbers must be contiguous 1..=100"
        );

        cleanup(&path);
    }

    #[test]
    fn stale_logger_picks_up_new_tail_on_next_log() {
        // A opens, B writes, A writes: A must pick up B's tail from disk.
        let path = temp_log_path();
        cleanup(&path);

        let mut logger_a = AuditLogger::open(&path).unwrap();
        let mut logger_b = AuditLogger::open(&path).unwrap();

        let session = Uuid::new_v4();

        logger_a
            .log_allow(session, "agent-a", "fs:read", "/a.txt")
            .unwrap();

        // B's stale in-memory tail ("genesis") must be corrected by the lock + re-read.
        logger_b
            .log_allow(session, "agent-b", "fs:read", "/b.txt")
            .unwrap();

        logger_a
            .log_allow(session, "agent-a", "fs:read", "/a2.txt")
            .unwrap();

        let logger = AuditLogger::open(&path).unwrap();
        let entries = logger.read_all().unwrap();
        assert_eq!(entries.len(), 3);
        logger.verify_chain().unwrap_or_else(|e| {
            panic!("chain broken after interleaved writes: {}", e);
        });

        assert_eq!(entries[0].agent_name, "agent-a");
        assert_eq!(entries[1].agent_name, "agent-b");
        assert_eq!(entries[2].agent_name, "agent-a");

        cleanup(&path);
    }

    #[test]
    fn decision_counts_json_serialization() {
        let counts = DecisionCounts {
            total: 10,
            allowed: 7,
            denied: 3,
        };
        let json = serde_json::to_string_pretty(&counts).unwrap();
        assert!(json.contains("\"total\": 10"));
        assert!(json.contains("\"allowed\": 7"));
        assert!(json.contains("\"denied\": 3"));

        let parsed: DecisionCounts = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.total, 10);
        assert_eq!(parsed.allowed, 7);
        assert_eq!(parsed.denied, 3);
    }

    #[test]
    fn audit_entry_json_roundtrip() {
        let entry = AuditEntry {
            seq: 1,
            timestamp: Utc::now(),
            session_id: Uuid::new_v4(),
            agent_name: "demo-agent".into(),
            identity_id: None,
            action: "network:outbound".into(),
            resource: "https://api.github.com".into(),
            decision: Decision::Deny("Domain not in allowlist".into()),
            prev_hash: "genesis".into(),
            self_hash: "abc123".into(),
        };

        let json = serde_json::to_string_pretty(&entry).unwrap();

        assert!(json.contains("\"seq\": 1"));
        assert!(json.contains("\"agent_name\": \"demo-agent\""));
        assert!(json.contains("\"action\": \"network:outbound\""));
        assert!(json.contains("\"resource\": \"https://api.github.com\""));
        assert!(json.contains("\"prev_hash\": \"genesis\""));
        assert!(json.contains("\"self_hash\": \"abc123\""));
        assert!(json.contains("\"deny\": \"Domain not in allowlist\""));

        let parsed: AuditEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.seq, 1);
        assert_eq!(parsed.agent_name, "demo-agent");
        assert!(parsed.decision.is_denied());
        assert_eq!(parsed.decision.reason(), "Domain not in allowlist");
    }

    #[test]
    fn audit_entry_json_allow_decision() {
        let entry = AuditEntry {
            seq: 2,
            timestamp: Utc::now(),
            session_id: Uuid::new_v4(),
            agent_name: "test-agent".into(),
            identity_id: None,
            action: "fs:read".into(),
            resource: "/workspace/file.txt".into(),
            decision: Decision::Allow,
            prev_hash: "prevhash".into(),
            self_hash: "selfhash".into(),
        };

        let json = serde_json::to_string_pretty(&entry).unwrap();
        assert!(json.contains("\"decision\": \"allow\""));
        assert!(json.contains("\"seq\": 2"));

        let parsed: AuditEntry = serde_json::from_str(&json).unwrap();
        assert!(parsed.decision.is_allowed());
    }

    #[test]
    fn audit_entries_array_json() {
        let mut entries = Vec::new();
        for i in 0..3 {
            entries.push(AuditEntry {
                seq: i + 1,
                timestamp: Utc::now(),
                session_id: Uuid::new_v4(),
                agent_name: format!("agent-{}", i),
                identity_id: None,
                action: "fs:read".into(),
                resource: format!("/file/{}", i),
                decision: Decision::Allow,
                prev_hash: if i == 0 {
                    "genesis".into()
                } else {
                    "hash".into()
                },
                self_hash: "hash".into(),
            });
        }

        let json = serde_json::to_string_pretty(&entries).unwrap();
        assert!(json.starts_with('['));
        assert!(json.ends_with(']'));
        assert_eq!(json.matches("\"seq\"").count(), 3);

        let parsed: Vec<AuditEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].agent_name, "agent-0");
        assert_eq!(parsed[2].agent_name, "agent-2");
    }

    #[test]
    fn rotation_config_defaults() {
        let config = RotationConfig::default();
        assert_eq!(config.max_size_bytes, DEFAULT_MAX_LOG_SIZE);
        assert_eq!(config.max_age_days, DEFAULT_MAX_LOG_AGE_DAYS);
        assert_eq!(config.max_files, DEFAULT_MAX_LOG_FILES);
    }

    #[test]
    fn rotation_creates_rotated_file() {
        let path = temp_log_path();
        cleanup(&path);

        let config = RotationConfig {
            max_size_bytes: 100, // 100 bytes — tiny
            max_age_days: 365,
            max_files: 3,
        };
        let mut logger = AuditLogger::open_with_rotation(&path, config).unwrap();
        let sid = Uuid::new_v4();

        for i in 0..20 {
            logger
                .log_allow(sid, "agent", "fs:read", &format!("/data/file_{}.txt", i))
                .unwrap();
        }

        assert!(path.exists(), "current log file should exist");

        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let pattern = format!("{}.rotated.", stem);
        let rotated_count = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name().to_string_lossy().starts_with(&pattern)
                    && e.file_name().to_string_lossy().ends_with(&ext)
            })
            .count();
        assert!(
            rotated_count >= 1,
            "expected at least 1 rotated file, got {}",
            rotated_count
        );

        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&pattern) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        cleanup(&path);
    }

    #[test]
    fn rotation_resets_chain() {
        let path = temp_log_path();
        cleanup(&path);

        let config = RotationConfig {
            max_size_bytes: 100,
            max_age_days: 365,
            max_files: 3,
        };
        let mut logger = AuditLogger::open_with_rotation(&path, config).unwrap();
        let sid = Uuid::new_v4();

        for i in 0..20 {
            logger
                .log_allow(sid, "agent", "fs:read", &format!("/data/file_{}.txt", i))
                .unwrap();
        }

        let entry = logger
            .log_allow(sid, "agent", "fs:read", "/new_file.txt")
            .unwrap();
        assert_eq!(entry.seq, 1, "new file should start at seq 1");
        // The fresh file's first entry must link CHAIN:<tip>, not genesis — else rotated files could be swapped undetected.
        let rotated_tip = {
            let dir = path.parent().unwrap();
            let stem = path.file_stem().unwrap().to_string_lossy();
            let ext = path
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            newest_rotated_tip_from(dir, &stem, &ext)
                .expect("rotated file should exist after rotation")
        };
        assert_eq!(
            entry.prev_hash,
            format!("CHAIN:{}", rotated_tip),
            "first entry of new file must link to the rotated file's chain tip"
        );

        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let _ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let pattern = format!("{}.rotated.", stem);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&pattern) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        cleanup(&path);
    }

    #[test]
    fn verify_accepts_genesis_first_entry_after_empty_rotation() {
        // Regression: rotating an EMPTY log leaves pending_chain_link None, so the fresh file's
        // first entry is plain "genesis" — verify must accept that, not demand CHAIN:<tip>.
        let path = temp_log_path();
        cleanup(&path);
        let mut logger = AuditLogger::open(&path).unwrap();

        let count = logger.rotate_now().unwrap();
        assert_eq!(count, 0, "empty log rotates 0 entries");

        let sid = Uuid::new_v4();
        let entry = logger
            .log_allow(sid, "agent", "fs:read", "/after-empty-rotation")
            .unwrap();
        assert_eq!(entry.seq, 1);
        assert_eq!(
            entry.prev_hash, "genesis",
            "empty rotation stores no pending link, so first entry starts at genesis"
        );

        logger
            .verify_chain_with_rotations()
            .expect("verify must accept genesis first entry after empty rotation");

        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let pattern = format!("{}.rotated.", stem);
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_name().to_string_lossy().starts_with(&pattern) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        cleanup(&path);
    }

    #[test]
    fn rotate_now_returns_entry_count() {
        let path = temp_log_path();
        let mut logger = AuditLogger::open(&path).unwrap();
        let sid = Uuid::new_v4();

        logger.log_allow(sid, "agent", "fs:read", "/a").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/b").unwrap();
        logger.log_allow(sid, "agent", "fs:read", "/c").unwrap();

        let count = logger.rotate_now().unwrap();
        assert_eq!(count, 3, "rotate_now should return 3 entries");

        assert_eq!(logger.read_all().unwrap().len(), 0);

        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let _ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let pattern = format!("{}.rotated.", stem);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&pattern) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        cleanup(&path);
    }

    #[test]
    fn rotation_prunes_old_files() {
        let path = temp_log_path();
        cleanup(&path);

        let config = RotationConfig {
            max_size_bytes: 50, // very tiny
            max_age_days: 365,
            max_files: 2,
        };
        let mut logger = AuditLogger::open_with_rotation(&path, config).unwrap();
        let sid = Uuid::new_v4();

        for i in 0..50 {
            logger
                .log_allow(sid, "agent", "fs:read", &format!("/data/file_{}.txt", i))
                .unwrap();
        }

        let dir = path.parent().unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy();
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let pattern = format!("{}.rotated.", stem);
        let rotated_count = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name().to_string_lossy().starts_with(&pattern)
                    && e.file_name().to_string_lossy().ends_with(&ext)
            })
            .count();
        assert!(
            rotated_count <= 2,
            "expected at most 2 rotated files, got {}",
            rotated_count
        );

        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&pattern) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        cleanup(&path);
    }

    #[test]
    fn rotation_config_serde_roundtrip() {
        let config = RotationConfig {
            max_size_bytes: 5 * 1024 * 1024,
            max_age_days: 7,
            max_files: 10,
        };
        let json = serde_json::to_string(&config).unwrap();
        let parsed: RotationConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.max_size_bytes, 5 * 1024 * 1024);
        assert_eq!(parsed.max_age_days, 7);
        assert_eq!(parsed.max_files, 10);
    }
}
