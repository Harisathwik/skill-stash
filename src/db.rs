use crate::diagnostics::{record, Event};
use rusqlite::{params, Connection, Result as SqlResult, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum DbError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no skill-stash directory: {0}")]
    NoDataDir(String),
    #[error("invalid data: {0}")]
    InvalidData(String),
}

pub(crate) const MAX_SEARCH_QUERY_BYTES: usize = 1000;

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open() -> Result<Self, DbError> {
        let path = db_path().inspect_err(|_| record(Event::DbOpenFailed))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DbError::NoDataDir(e.to_string()))
                .inspect_err(|_| record(Event::DbOpenFailed))?;
        }
        let conn = Connection::open(&path).inspect_err(|_| record(Event::DbOpenFailed))?;
        let db = Self { conn };
        db.migrate()
            .inspect_err(|_| record(Event::DbSchemaFailed))?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), DbError> {
        self.conn.execute_batch(SCHEMA)?;
        // v0.6 migration: add component_type and category columns
        for col in [
            "component_type TEXT DEFAULT 'skill'",
            "category TEXT",
            "topics TEXT",
            "last_fetch_error TEXT",
            "pinned INTEGER DEFAULT 0",
        ] {
            let name = col.split_whitespace().next().unwrap();
            let has = self
                .conn
                .query_row(
                    &format!(
                        "SELECT COUNT(*) FROM pragma_table_info('skills') WHERE name='{name}'"
                    ),
                    [],
                    |r| r.get::<_, usize>(0),
                )
                .unwrap_or(0);
            if has == 0 {
                let _ = self
                    .conn
                    .execute_batch(&format!("ALTER TABLE skills ADD COLUMN {col};"));
            }
        }
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS skill_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                full_name TEXT NOT NULL,
                version INTEGER NOT NULL,
                content TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                created_at TEXT DEFAULT (datetime('now')),
                UNIQUE(full_name, version)
            );",
        )?;
        self.migrate_search_index()?;
        // Keep transient query terms in memory and tokenize them exactly like the index.
        self.conn.execute_batch(
            "PRAGMA temp_store=MEMORY;
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.search_terms USING fts5(term, tokenize='unicode61');
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.search_tokens USING fts5vocab(search_terms, instance);",
        )?;
        Ok(())
    }

    fn migrate_search_index(&self) -> Result<(), DbError> {
        let current = || {
            self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_schema
                 WHERE type = 'table' AND name = 'skills_fts' AND instr(lower(sql), 'porter unicode61') = 0)",
                [],
                |row| row.get::<_, bool>(0),
            )
        };
        if !current()? {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            // Another process may have rebuilt the derived index while we waited.
            if !current()? {
                tx.execute_batch("DROP TABLE IF EXISTS skills_fts;")?;
                tx.execute_batch(SEARCH_INDEX_SCHEMA)?;
                self.rebuild_fts()?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    pub fn add_skill(&self, skill: &SkillRow) -> Result<(), DbError> {
        self.add_skill_no_rebuild(skill)?;
        self.rebuild_fts()?;
        let _ = self.log_operation("add", &skill.full_name);
        Ok(())
    }

    pub fn add_skill_no_rebuild(&self, skill: &SkillRow) -> Result<(), DbError> {
        let triggers = skill
            .triggers
            .clone()
            .or_else(|| crate::fetch::auto_extract_triggers(&skill.description));
        let category = skill
            .category
            .clone()
            .or_else(|| auto_categorize(&skill.name, &skill.description, skill.tags.as_deref()));
        let topics = skill
            .topics
            .clone()
            .or_else(|| auto_topics(&skill.name, &skill.description, skill.tags.as_deref()));
        let enriched = SkillRow {
            full_name: skill.full_name.clone(),
            name: skill.name.clone(),
            source_id: skill.source_id.clone(),
            description: skill.description.clone(),
            tags: skill.tags.clone(),
            triggers,
            source_url: skill.source_url.clone(),
            content: skill.content.clone(),
            quality_score: skill.quality_score,
            component_type: skill.component_type.clone(),
            category,
            topics,
        };
        let score = compute_quality_score(&enriched);
        let content_hash = enriched.content.as_ref().map(|c| {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(c.as_bytes());
            format!("{:x}", hasher.finalize())
        });
        self.conn.execute(
            "INSERT OR REPLACE INTO skills (full_name, name, source_id, description, tags, triggers, source_url, content, content_hash, quality_score, component_type, category, topics)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                enriched.full_name, enriched.name, enriched.source_id, enriched.description,
                enriched.tags, enriched.triggers, enriched.source_url, enriched.content,
                content_hash, score, enriched.component_type, enriched.category, enriched.topics,
            ],
        )?;
        // Auto-embed: every skill gets a searchable embedding on add
        let embed_text = crate::embed::skill_embed_text(
            &enriched.name,
            &enriched.description,
            enriched.tags.as_deref(),
            enriched.triggers.as_deref(),
        );
        let embedding = crate::embed::hash_embed(&embed_text);
        let emb_bytes = crate::embed::embedding_to_bytes(&embedding);
        self.store_embedding(&enriched.full_name, &emb_bytes)?;
        Ok(())
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SkillRow>, DbError> {
        self.search_filtered(query, limit, None, None)
    }

    pub fn list_all(&self) -> Result<Vec<SkillRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, name, source_id, description, tags, triggers, source_url, content, quality_score, component_type, category, topics
             FROM skills ORDER BY name"
        )?;
        let rows = stmt.query_map([], |row| Ok(skill_from_row(row)))?;
        rows.collect::<SqlResult<Vec<_>>>().map_err(DbError::from)
    }

    pub fn search_filtered(
        &self,
        query: &str,
        limit: usize,
        source: Option<&str>,
        exclude: Option<&str>,
    ) -> Result<Vec<SkillRow>, DbError> {
        if query.len() > MAX_SEARCH_QUERY_BYTES {
            return Err(DbError::InvalidData(format!(
                "search query exceeds {MAX_SEARCH_QUERY_BYTES} bytes"
            )));
        }
        if limit == 0 {
            return Ok(vec![]);
        }
        let words = keyword_terms(query);
        let (query, evidence) = match words.as_slice() {
            [] => return Ok(vec![]),
            [word] => {
                let (prefix, forms) = keyword_match_group(word);
                (quote_match_group(prefix, &forms), None)
            }
            _ => self.distinct_search_terms(&words)?,
        };
        if query.is_empty() {
            return Ok(vec![]);
        }
        let mut stmt = self.conn.prepare_cached(
            "WITH hit AS MATERIALIZED (
                 SELECT term.value ->> 1 AS phrase, f.rowid AS rid
                 FROM json_each(?5) AS term JOIN skills_fts(term.value ->> 0) AS f
             )
             SELECT s.full_name, s.name, s.source_id, s.description, s.tags, s.triggers, s.source_url, s.content, s.quality_score, s.component_type, s.category, s.topics
             FROM skills_fts
             JOIN skills s ON s.rowid = skills_fts.rowid
             WHERE skills_fts MATCH ?1
               AND (?3 IS NULL OR s.source_id = ?3)
               AND (?4 IS NULL OR s.source_id != ?4)
               AND (?5 IS NULL OR (SELECT count(*) FROM (
                   SELECT 1 FROM hit h WHERE h.rid = s.rowid AND NOT EXISTS (
                       SELECT 1 FROM hit o WHERE o.rid = s.rowid
                       AND length(o.phrase) > length(h.phrase)
                       AND instr(o.phrase, h.phrase) > 0
                   ) LIMIT 2
               )) = 2)
             ORDER BY bm25(skills_fts, 5.0, 3.0, 2.0, 10.0), s.full_name
             LIMIT ?2"
        )?;
        // Leave room for near-duplicate descriptions to be removed after ranking.
        let candidate_limit = i64::try_from(limit.saturating_mul(3)).unwrap_or(i64::MAX);
        let rows = stmt.query_map(
            params![query, candidate_limit, source, exclude, evidence],
            |row| Ok(skill_from_row(row)),
        )?;
        let mut results = dedup_results(rows.collect::<SqlResult<Vec<_>>>()?);
        results.truncate(limit);
        Ok(results)
    }

    fn distinct_search_terms(&self, terms: &[String]) -> Result<(String, Option<String>), DbError> {
        // Normalize by indexed token sequence, not spelling. Keep shorter phrases
        // eligible when a result does not match the longer phrase containing them.
        let encoded = encode_search_terms(terms)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO temp.search_terms(rowid, term) SELECT key, value FROM json_each(?1)",
            [encoded],
        )?;
        let distinct = {
            let mut stmt = tx.prepare_cached(
                "SELECT min(doc), phrase FROM (
                     SELECT doc, ' ' || group_concat(term, ' ' ORDER BY offset) || ' ' AS phrase
                     FROM temp.search_tokens GROUP BY doc
                 ) GROUP BY phrase ORDER BY min(doc)",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((&terms[row.get::<_, usize>(0)?], row.get::<_, String>(1)?))
            })?;
            rows.collect::<SqlResult<Vec<_>>>()?
        };
        tx.rollback()?;
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for (word, phrase) in &distinct {
            let (prefix, forms) = keyword_match_group(word);
            let indexed_prefix = phrase
                .trim()
                .rsplit_once(' ')
                .map_or("", |(prefix, _)| prefix);
            if seen.contains(&(indexed_prefix, Cow::Borrowed(forms[0].as_ref()))) {
                continue;
            }
            groups.push((quote_match_group(prefix, &forms), phrase));
            seen.extend(forms.into_iter().map(|form| (indexed_prefix, form)));
        }
        if let Some(index) = groups.iter().position(|(_, longest)| {
            groups
                .iter()
                .all(|(_, phrase)| longest.contains(phrase.as_str()))
        }) {
            return Ok((groups.swap_remove(index).0, None));
        }
        let evidence = (groups.len() > 1)
            .then(|| encode_search_terms(&groups))
            .transpose()?;
        let query = groups
            .iter()
            .map(|(group, _)| group.as_str())
            .collect::<Vec<_>>()
            .join(" OR ");
        Ok((query, evidence))
    }

    pub fn list_lightweight(&self) -> Result<Vec<SkillRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, name, source_id, description, tags, triggers, source_url, NULL, quality_score, component_type, category, topics
             FROM skills ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| Ok(skill_from_row(row)))?;
        rows.collect::<SqlResult<Vec<_>>>().map_err(DbError::from)
    }

    pub fn get_skill(&self, full_name: &str) -> Result<Option<SkillRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, name, source_id, description, tags, triggers, source_url, content, quality_score, component_type, category, topics
             FROM skills WHERE full_name = ?1"
        )?;
        let mut rows = stmt.query_map(params![full_name], |row| Ok(skill_from_row(row)))?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    pub fn record_load(&self, full_name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE skills SET use_count = use_count + 1, last_used = datetime('now') WHERE full_name = ?1",
            params![full_name],
        )?;
        Ok(())
    }

    pub fn mark_installed(&self, full_name: &str, path: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE skills SET installed = 1, install_path = ?2 WHERE full_name = ?1",
            params![full_name, path],
        )?;
        let _ = self.log_operation("install", full_name);
        Ok(())
    }

    pub fn log_operation(&self, op_type: &str, skill_name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO operation_log (op_type, skill_name) VALUES (?1, ?2)",
            params![op_type, skill_name],
        )?;
        Ok(())
    }

    pub fn get_last_operation(&self) -> Result<Option<(i64, String, String, String)>, DbError> {
        match self.conn.query_row(
            "SELECT id, op_type, skill_name, created_at FROM operation_log ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn delete_operation(&self, id: i64) -> Result<(), DbError> {
        self.conn
            .execute("DELETE FROM operation_log WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn get_recent_ops(&self, limit: usize) -> Result<Vec<(String, String, String)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT op_type, skill_name, created_at FROM operation_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn usage_report(&self) -> Result<UsageReport, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, use_count FROM skills WHERE use_count > 0 ORDER BY use_count DESC LIMIT 10"
        )?;
        let most_used: Vec<(String, i32)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        drop(stmt);
        let total_loads: i64 =
            self.conn
                .query_row("SELECT COALESCE(SUM(use_count), 0) FROM skills", [], |r| {
                    r.get(0)
                })?;
        let never_used: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM skills WHERE use_count = 0 AND content IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        let mut stmt2 = self.conn.prepare(
            "SELECT op_type, skill_name, created_at FROM operation_log ORDER BY id DESC LIMIT 20",
        )?;
        let recent_ops: Vec<(String, String, String)> = stmt2
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(UsageReport {
            most_used,
            total_loads,
            never_used,
            recent_ops,
        })
    }

    pub fn stats(&self) -> Result<StatsResult, DbError> {
        let total: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM skills", [], |r| r.get(0))?;
        let with_content: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM skills WHERE content IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        let (avg_q, min_q, max_q) = if total > 0 {
            self.conn.query_row(
                "SELECT AVG(quality_score), MIN(quality_score), MAX(quality_score) FROM skills",
                [],
                |r| {
                    Ok((
                        r.get::<_, f64>(0)?,
                        r.get::<_, i32>(1)?,
                        r.get::<_, i32>(2)?,
                    ))
                },
            )?
        } else {
            (0.0, 0, 0)
        };
        let mut top3_stmt = self.conn.prepare(
            "SELECT full_name, quality_score FROM skills ORDER BY quality_score DESC LIMIT 3",
        )?;
        let top3: Vec<(String, i32)> = top3_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        let mut src_stmt = self.conn.prepare(
            "SELECT source_id, COUNT(*) FROM skills GROUP BY source_id ORDER BY COUNT(*) DESC",
        )?;
        let sources: Vec<(String, usize)> = src_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        let db_bytes = db_path()
            .ok()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(StatsResult {
            total,
            with_content,
            avg_quality: avg_q,
            min_quality: min_q,
            max_quality: max_q,
            top3,
            sources,
            db_bytes,
        })
    }

    pub fn export_all(&self) -> Result<String, DbError> {
        let skills = self.list_all()?;
        let exports: Vec<SkillExport> = skills
            .into_iter()
            .map(|s| SkillExport {
                full_name: s.full_name,
                name: s.name,
                source_id: s.source_id,
                description: s.description,
                tags: s.tags,
                triggers: s.triggers,
                source_url: s.source_url,
                quality_score: s.quality_score,
                component_type: s.component_type,
                category: s.category,
                topics: s.topics,
            })
            .collect();
        Ok(serde_json::to_string_pretty(&exports).unwrap_or_default())
    }

    pub fn export_discovery(&self) -> Result<String, DbError> {
        let skills = self.list_all()?;
        let skill_entries: Vec<serde_json::Value> = skills
            .into_iter()
            .map(|s| {
                let topics_arr: Vec<&str> = s
                    .topics
                    .as_deref()
                    .map(|t| t.split(',').collect())
                    .unwrap_or_default();
                serde_json::json!({
                    "name": s.name,
                    "full_name": s.full_name,
                    "type": s.component_type,
                    "description": s.description,
                    "topics": topics_arr,
                    "source_url": s.source_url,
                    "quality_score": s.quality_score,
                    "has_content": s.content.is_some(),
                })
            })
            .collect();
        let exported_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string();
        let discovery = serde_json::json!({
            "$schema": "agentskills.io/discovery/0.2.0",
            "provider": "skill-stash",
            "version": env!("CARGO_PKG_VERSION"),
            "exported_at": exported_at,
            "count": skill_entries.len(),
            "skills": skill_entries,
        });
        Ok(serde_json::to_string_pretty(&discovery).unwrap_or_default())
    }

    pub fn import_json(&self, json_str: &str) -> Result<usize, DbError> {
        let exports: Vec<SkillExport> = serde_json::from_str(json_str)
            .map_err(|e| DbError::InvalidData(format!("invalid JSON: {e}")))?;
        let mut count = 0;
        for e in exports {
            self.add_skill_no_rebuild(&SkillRow {
                full_name: e.full_name,
                name: e.name,
                source_id: e.source_id,
                description: e.description,
                tags: e.tags,
                triggers: e.triggers,
                source_url: e.source_url,
                content: None,
                quality_score: e.quality_score,
                component_type: e.component_type,
                category: e.category,
                topics: e.topics,
            })?;
            count += 1;
        }
        self.rebuild_fts()?;
        Ok(count)
    }

    pub fn remove_skill(&self, full_name: &str) -> Result<bool, DbError> {
        let deleted = self.conn.execute(
            "DELETE FROM skills WHERE full_name = ?1",
            params![full_name],
        )?;
        if deleted > 0 {
            self.rebuild_fts()?;
            let _ = self.log_operation("remove", full_name);
        }
        Ok(deleted > 0)
    }

    pub fn health_check(&self) -> Result<HealthResult, DbError> {
        let table_count: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
            [],
            |r| r.get(0),
        )?;
        let skill_count: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM skills", [], |r| r.get(0))?;
        let fts_ok = self
            .conn
            .prepare("SELECT rowid FROM skills_fts LIMIT 1")
            .and_then(|mut s| s.query([]).map(|_| ()))
            .is_ok();
        let mut issues = Vec::new();
        let bad_desc: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM skills WHERE description = ''",
            [],
            |r| r.get(0),
        )?;
        if bad_desc > 0 {
            issues.push(format!("{bad_desc} skills with empty description"));
        }
        let db_size_bytes = db_path()
            .ok()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(HealthResult {
            db_size_bytes,
            table_count,
            fts_ok,
            skill_count,
            issues,
        })
    }

    pub fn prune_unused(&self, dry_run: bool) -> Result<Vec<String>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT full_name FROM skills WHERE use_count = 0 AND content IS NULL")?;
        let names: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<SqlResult<Vec<_>>>()?;
        if !dry_run && !names.is_empty() {
            self.conn.execute(
                "DELETE FROM skills WHERE use_count = 0 AND content IS NULL",
                [],
            )?;
            self.rebuild_fts()?;
        }
        Ok(names)
    }

    // --- Embedding storage ---

    pub fn get_skills_with_source_url(
        &self,
    ) -> Result<Vec<(String, String, Option<String>)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, source_url, content_hash FROM skills WHERE source_url IS NOT NULL AND source_url != '' AND COALESCE(pinned, 0) = 0"
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn pin_skill(&self, full_name: &str) -> Result<bool, DbError> {
        let changed = self.conn.execute(
            "UPDATE skills SET pinned = 1 WHERE full_name = ?1",
            params![full_name],
        )?;
        if changed > 0 {
            let _ = self.log_operation("pin", full_name);
        }
        Ok(changed > 0)
    }

    pub fn unpin_skill(&self, full_name: &str) -> Result<bool, DbError> {
        let changed = self.conn.execute(
            "UPDATE skills SET pinned = 0 WHERE full_name = ?1",
            params![full_name],
        )?;
        if changed > 0 {
            let _ = self.log_operation("unpin", full_name);
        }
        Ok(changed > 0)
    }

    #[allow(dead_code)]
    pub fn is_pinned(&self, full_name: &str) -> bool {
        self.conn
            .query_row(
                "SELECT COALESCE(pinned, 0) FROM skills WHERE full_name = ?1",
                params![full_name],
                |r| r.get::<_, i32>(0),
            )
            .unwrap_or(0)
            == 1
    }

    pub fn count_pinned(&self) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM skills WHERE COALESCE(pinned, 0) = 1",
                [],
                |r| r.get::<_, usize>(0),
            )
            .unwrap_or(0)
    }

    pub fn update_description(&self, full_name: &str, description: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE skills SET description = ?1 WHERE full_name = ?2",
            params![description, full_name],
        )?;
        Ok(())
    }

    pub fn update_skill_content(
        &self,
        full_name: &str,
        content: &str,
        hash: &str,
    ) -> Result<(), DbError> {
        // Save current content as a version before overwriting
        if let Ok(Some(current)) = self.get_skill(full_name) {
            if let Some(old_content) = &current.content {
                let old_hash = current
                    .content
                    .as_ref()
                    .map(|_| String::new())
                    .unwrap_or_default();
                let _ = self.save_version(full_name, old_content, &old_hash);
            }
        }
        self.conn.execute(
            "UPDATE skills SET content = ?1, content_hash = ?2, updated_at = datetime('now') WHERE full_name = ?3",
            params![content, hash, full_name],
        )?;
        let _ = self.log_operation("update", full_name);
        Ok(())
    }

    pub fn save_version(&self, full_name: &str, content: &str, hash: &str) -> Result<i32, DbError> {
        let next_ver: i32 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM skill_versions WHERE full_name = ?1",
            params![full_name],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO skill_versions (full_name, version, content, content_hash) VALUES (?1, ?2, ?3, ?4)",
            params![full_name, next_ver, content, hash],
        )?;
        Ok(next_ver)
    }

    pub fn list_versions(&self, full_name: &str) -> Result<Vec<(i32, String, String)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT version, content_hash, created_at FROM skill_versions WHERE full_name = ?1 ORDER BY version DESC",
        )?;
        let rows = stmt
            .query_map(params![full_name], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_version_content(
        &self,
        full_name: &str,
        version: i32,
    ) -> Result<Option<String>, DbError> {
        match self.conn.query_row(
            "SELECT content FROM skill_versions WHERE full_name = ?1 AND version = ?2",
            params![full_name, version],
            |r| r.get(0),
        ) {
            Ok(content) => Ok(Some(content)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn rollback_to_version(&self, full_name: &str, version: i32) -> Result<bool, DbError> {
        if let Some(content) = self.get_version_content(full_name, version)? {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(content.as_bytes());
            let hash = format!("{:x}", hasher.finalize());
            self.conn.execute(
                "UPDATE skills SET content = ?1, content_hash = ?2, updated_at = datetime('now') WHERE full_name = ?3",
                params![content, hash, full_name],
            )?;
            self.rebuild_fts()?;
            let _ = self.log_operation("rollback", full_name);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn get_failed_skills(&self) -> Result<Vec<(String, String, Option<String>)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, source_url, content_hash FROM skills WHERE last_fetch_error IS NOT NULL AND source_url LIKE 'https://%'"
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn mark_fetch_error(&self, full_name: &str, error: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE skills SET last_fetch_error = ?1 WHERE full_name = ?2",
            params![error, full_name],
        )?;
        Ok(())
    }

    pub fn clear_fetch_error(&self, full_name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE skills SET last_fetch_error = NULL WHERE full_name = ?1",
            params![full_name],
        )?;
        Ok(())
    }

    pub fn get_broken_skills(&self) -> Result<Vec<(String, String)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT full_name, last_fetch_error FROM skills WHERE last_fetch_error IS NOT NULL",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn store_embedding(&self, full_name: &str, embedding: &[u8]) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO skill_embeddings (full_name, embedding) VALUES (?1, ?2)",
            params![full_name, embedding],
        )?;
        Ok(())
    }

    pub fn embedding_count(&self) -> Result<usize, DbError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM skill_embeddings", [], |r| r.get(0))
            .unwrap_or(0))
    }

    pub fn has_embedding(&self, full_name: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM skill_embeddings WHERE full_name = ?1",
                params![full_name],
                |_| Ok(()),
            )
            .is_ok()
    }

    // shortcut: loads all embeddings per search, fine for <10K skills; cache or prefilter at scale
    pub fn semantic_search(
        &self,
        query_embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<(String, f32)>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT full_name, embedding FROM skill_embeddings")?;
        let rows: Vec<(String, Vec<u8>)> = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<SqlResult<Vec<_>>>()?;

        let mut scored: Vec<(String, f32)> = rows
            .into_iter()
            .map(|(name, bytes)| {
                let emb = crate::embed::bytes_to_embedding(&bytes);
                let sim = crate::embed::cosine_similarity(query_embedding, &emb);
                (name, sim)
            })
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);
        Ok(scored)
    }

    /// Hybrid search: BM25 keyword + semantic cosine similarity, merged and deduplicated.
    pub fn hybrid_search(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        limit: usize,
    ) -> Result<Vec<SkillRow>, DbError> {
        let Some(query_embedding) = query_embedding else {
            return self.search(query, limit);
        };
        let candidate_limit = limit.saturating_mul(2);
        let bm25 = self.search(query, candidate_limit)?;

        // Build score map: BM25 matches get 1.0
        let mut scores: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
        for (i, s) in bm25.iter().enumerate() {
            // Higher rank = higher score (first result gets 1.0, decays)
            let rank_score = 1.0 - (i as f32 * 0.1).min(0.9);
            scores.insert(s.full_name.clone(), rank_score);
        }

        // Semantic results
        if let Ok(semantic) = self.semantic_search(query_embedding, candidate_limit) {
            for (name, similarity) in semantic {
                // Zero includes incompatible vector dimensions; neither zero nor negative
                // similarity is evidence for a semantic-only hit.
                if similarity > 0.0 {
                    let entry = scores.entry(name).or_insert(0.0);
                    *entry = entry.max(similarity);
                }
            }
        }

        // Sort by score, fetch full SkillRow for top N
        let mut ranked: Vec<(String, f32)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(limit);

        let mut results = Vec::new();
        for (name, _) in &ranked {
            if let Ok(Some(row)) = self.get_skill(name) {
                results.push(row);
            }
        }
        Ok(dedup_results(results))
    }

    pub fn search_by_tags(&self, tags: &[&str], limit: usize) -> Result<Vec<SkillRow>, DbError> {
        if tags.is_empty() {
            return Ok(vec![]);
        }
        let conditions: Vec<String> = tags
            .iter()
            .enumerate()
            .map(|(i, _)| {
                format!(
                    "(s.tags LIKE ?{} OR s.name LIKE ?{} OR s.description LIKE ?{})",
                    i * 3 + 1,
                    i * 3 + 2,
                    i * 3 + 3
                )
            })
            .collect();
        let sql = format!(
            "SELECT s.full_name, s.name, s.source_id, s.description, s.tags, s.triggers, s.source_url, s.content, s.quality_score, s.component_type, s.category, s.topics,
                    ({}) as match_count
             FROM skills s
             WHERE {}
             ORDER BY match_count DESC, s.quality_score DESC
             LIMIT ?{}",
            tags.iter()
                .enumerate()
                .map(|(i, _)| format!("(CASE WHEN s.tags LIKE ?{} THEN 1 ELSE 0 END)", i * 3 + 1))
                .collect::<Vec<_>>()
                .join(" + "),
            conditions.join(" OR "),
            tags.len() * 3 + 1,
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut param_values: Vec<String> = Vec::new();
        for tag in tags {
            let pattern = format!("%{tag}%");
            param_values.push(pattern.clone());
            param_values.push(pattern.clone());
            param_values.push(pattern);
        }
        param_values.push(limit.to_string());
        let params: Vec<&dyn rusqlite::types::ToSql> = param_values
            .iter()
            .map(|v| v as &dyn rusqlite::types::ToSql)
            .collect();
        let rows = stmt.query_map(params.as_slice(), |r| {
            Ok(SkillRow {
                full_name: r.get(0)?,
                name: r.get(1)?,
                source_id: r.get(2)?,
                description: r.get(3)?,
                tags: r.get(4)?,
                triggers: r.get(5)?,
                source_url: r.get(6)?,
                content: r.get(7)?,
                quality_score: r.get(8)?,
                component_type: r.get(9)?,
                category: r.get(10)?,
                topics: r.get(11)?,
            })
        })?;
        rows.collect::<SqlResult<Vec<_>>>().map_err(DbError::from)
    }

    // --- Profile management ---

    pub fn profile_create(&self, name: &str) -> Result<(), DbError> {
        // Profile exists implicitly when skills are linked. Just validate the name.
        if name.is_empty() || name.contains(' ') {
            return Err(DbError::InvalidData(
                "profile name must be non-empty with no spaces".into(),
            ));
        }
        Ok(())
    }

    pub fn profile_add_skill(&self, profile: &str, skill_name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO profiles (profile_name, skill_name) VALUES (?1, ?2)",
            params![profile, skill_name],
        )?;
        Ok(())
    }

    pub fn profile_remove_skill(&self, profile: &str, skill_name: &str) -> Result<bool, DbError> {
        let deleted = self.conn.execute(
            "DELETE FROM profiles WHERE profile_name = ?1 AND skill_name = ?2",
            params![profile, skill_name],
        )?;
        Ok(deleted > 0)
    }

    pub fn profile_list_all(&self) -> Result<Vec<(String, usize)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT profile_name, COUNT(*) FROM profiles GROUP BY profile_name ORDER BY profile_name",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn profile_get_skills(&self, profile: &str) -> Result<Vec<SkillRow>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT s.full_name, s.name, s.source_id, s.description, s.tags, s.triggers, s.source_url, s.content, s.quality_score, s.component_type, s.category, s.topics
             FROM profiles p JOIN skills s ON p.skill_name = s.full_name
             WHERE p.profile_name = ?1 ORDER BY s.name",
        )?;
        let rows = stmt
            .query_map(params![profile], |r| {
                Ok(SkillRow {
                    full_name: r.get(0)?,
                    name: r.get(1)?,
                    source_id: r.get(2)?,
                    description: r.get(3)?,
                    tags: r.get(4)?,
                    triggers: r.get(5)?,
                    source_url: r.get(6)?,
                    content: r.get(7)?,
                    quality_score: r.get(8)?,
                    component_type: r.get(9)?,
                    category: r.get(10)?,
                    topics: r.get(11)?,
                })
            })?
            .collect::<SqlResult<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn profile_set_active(&self, name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO config (key, value) VALUES ('active_profile', ?1)",
            params![name],
        )?;
        Ok(())
    }

    pub fn profile_get_active(&self) -> Result<String, DbError> {
        let active: String = self.conn.query_row(
            "SELECT value FROM config WHERE key = 'active_profile'",
            [],
            |r| r.get(0),
        )?;
        Ok(active)
    }

    // --- Recommendations ---

    pub fn related_by_tags(
        &self,
        skill_names: &[&str],
        limit: usize,
    ) -> Result<Vec<(SkillRow, String)>, DbError> {
        use std::collections::HashSet;

        let mut source_tags: HashSet<String> = HashSet::new();
        for name in skill_names {
            if let Ok(Some(skill)) = self.get_skill(name) {
                if let Some(tags) = &skill.tags {
                    for t in tags.split(',') {
                        let t = t.trim().to_lowercase();
                        if !t.is_empty() {
                            source_tags.insert(t);
                        }
                    }
                }
            }
        }
        if source_tags.is_empty() {
            return Ok(vec![]);
        }

        let exclude: HashSet<&str> = skill_names.iter().copied().collect();

        // Lightweight query: only fetch name + tags, not full content BLOBs
        let mut stmt = self
            .conn
            .prepare("SELECT full_name, tags FROM skills WHERE tags IS NOT NULL AND tags != ''")?;
        let candidates: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<SqlResult<Vec<_>>>()?;

        let mut scored: Vec<(String, Vec<String>)> = Vec::new();
        for (name, tags) in &candidates {
            if exclude.contains(name.as_str()) {
                continue;
            }
            let shared: Vec<String> = tags
                .split(',')
                .map(|t| t.trim().to_lowercase())
                .filter(|t| !t.is_empty() && source_tags.contains(t.as_str()))
                .collect();
            if !shared.is_empty() {
                scored.push((name.clone(), shared));
            }
        }

        scored.sort_by_key(|a| std::cmp::Reverse(a.1.len()));

        // Fetch full SkillRow only for the top N results
        let top_names: Vec<String> = scored.iter().take(limit).map(|(n, _)| n.clone()).collect();
        let top_shared: Vec<String> = scored
            .into_iter()
            .take(limit)
            .map(|(_, s)| s.join(","))
            .collect();
        let mut results = Vec::new();
        for (name, shared) in top_names.into_iter().zip(top_shared) {
            if let Ok(Some(skill)) = self.get_skill(&name) {
                results.push((skill, shared));
            }
        }
        Ok(results)
    }

    pub fn rebuild_fts(&self) -> Result<(), DbError> {
        self.conn
            .execute_batch("INSERT INTO skills_fts(skills_fts) VALUES('rebuild');")?;
        Ok(())
    }
}

fn skill_from_row(row: &rusqlite::Row) -> SkillRow {
    SkillRow {
        full_name: row.get(0).unwrap_or_default(),
        name: row.get(1).unwrap_or_default(),
        source_id: row.get(2).unwrap_or_default(),
        description: row.get(3).unwrap_or_default(),
        tags: row.get(4).unwrap_or_default(),
        triggers: row.get(5).unwrap_or_default(),
        source_url: row.get(6).unwrap_or_default(),
        content: row.get(7).unwrap_or_default(),
        quality_score: row.get(8).unwrap_or(0),
        component_type: row
            .get::<_, Option<String>>(9)
            .unwrap_or_default()
            .unwrap_or_else(|| "skill".into()),
        category: row.get(10).unwrap_or_default(),
        topics: row.get(11).unwrap_or_default(),
    }
}

pub(crate) fn data_dir() -> Result<PathBuf, DbError> {
    if let Some(path) = std::env::var_os("SKILL_STASH_DATA_DIR").filter(|path| !path.is_empty()) {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(DbError::NoDataDir(
                "SKILL_STASH_DATA_DIR must be absolute".into(),
            ));
        }
        return Ok(path);
    }
    let base = directories::BaseDirs::new()
        .ok_or_else(|| DbError::NoDataDir("cannot determine home directory".into()))?;
    Ok(base.home_dir().join(".skill-stash"))
}

pub(crate) fn db_path() -> Result<PathBuf, DbError> {
    Ok(data_dir()?.join("skills.db"))
}

fn dedup_results(results: Vec<SkillRow>) -> Vec<SkillRow> {
    let mut seen_descs: Vec<String> = Vec::new();
    let mut output: Vec<SkillRow> = Vec::new();
    for skill in results {
        let desc_key: String = skill.description.to_lowercase().chars().take(100).collect();
        let is_dup = seen_descs.iter().any(|seen| {
            if desc_key.len() < 20 || seen.len() < 20 {
                return false;
            }
            let matches = desc_key
                .chars()
                .zip(seen.chars())
                .filter(|(a, b)| a == b)
                .count();
            let max_len = desc_key.len().max(seen.len());
            matches * 100 / max_len > 80
        });
        if !is_dup {
            seen_descs.push(desc_key);
            output.push(skill);
        }
    }
    output
}

fn encode_search_terms(terms: &[impl Serialize]) -> Result<String, DbError> {
    serde_json::to_string(terms).map_err(|e| DbError::InvalidData(e.to_string()))
}

fn keyword_terms(query: &str) -> Vec<String> {
    const STOP_WORDS: &str = "a an and are as at be but by can could do does for from had has have how i in is it me my near not of on or our should so that the their them then they this to was we were what when where which who will with would you your";
    let mut terms: Vec<_> = query
        .split_whitespace()
        .filter_map(|word| {
            let word: String = word
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                .flat_map(char::to_lowercase)
                .collect();
            let trimmed = word.trim_matches(['-', '_']);
            if trimmed.is_empty() || STOP_WORDS.split_whitespace().any(|stop| stop == trimmed) {
                return None;
            }
            Some(if trimmed.len() == word.len() {
                word
            } else {
                trimmed.to_owned()
            })
        })
        .collect();
    // Overlapping groups need not contain the same spellings. Prefer shorter
    // terms, with a deterministic tie-breaker independent of query order.
    terms.sort_unstable_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    terms.dedup();
    terms
}

const INVARIANT_PLURAL_WORDS: &[&str] = &[
    "always",
    "canvas",
    "cas",
    "lens",
    "logistic",
    "logistics",
    "new",
    "news",
    "panda",
    "pandas",
    "rail",
    "rails",
    "series",
    "species",
    "window",
    "windows",
];

const MIN_PLURAL_WORD_LEN: usize = 3;

fn takes_es(word: &str) -> bool {
    word.ends_with(['s', 'x', 'z']) || word.ends_with("ch") || word.ends_with("sh")
}

fn keyword_match_group<'a>(term: &'a str) -> (&'a str, Vec<Cow<'a, str>>) {
    // Change only the last word of a punctuated name.
    let split = term.rfind(['-', '_']).map_or(0, |i| i + 1);
    let (prefix, word) = term.split_at(split);
    let mut forms = vec![Cow::Borrowed(word)];
    if word.len() < MIN_PLURAL_WORD_LEN
        || INVARIANT_PLURAL_WORDS.contains(&word)
        || !word.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return (prefix, forms);
    }

    let mut add = |form: Cow<'a, str>| {
        if form.len() >= MIN_PLURAL_WORD_LEN && !INVARIANT_PLURAL_WORDS.contains(&form.as_ref()) {
            forms.push(form);
        }
    };
    if let Some(base) = word.strip_suffix('s') {
        add(Cow::Borrowed(base));
    }
    add(Cow::Owned(format!("{word}s")));
    if let Some(base) = word.strip_suffix("es").filter(|base| takes_es(base)) {
        add(Cow::Borrowed(base));
    }
    if takes_es(word) {
        add(Cow::Owned(format!("{word}es")));
    }
    if let Some(base) = word.strip_suffix("ies") {
        add(Cow::Owned(format!("{base}y")));
        add(Cow::Owned(format!("{base}ie")));
    }
    if let Some(base) = word.strip_suffix('y').filter(|base| {
        base.as_bytes()
            .last()
            .is_some_and(|b| !b"aeiou".contains(b))
    }) {
        add(Cow::Owned(format!("{base}ies")));
    }
    (prefix, forms)
}

fn quote_match_group(prefix: &str, forms: &[Cow<'_, str>]) -> String {
    let mut query = String::new();
    if forms.len() > 1 {
        query.push('(');
    }
    for (i, form) in forms.iter().enumerate() {
        if i != 0 {
            query.push_str(" OR ");
        }
        query.push('"');
        query.push_str(prefix);
        query.push_str(form);
        query.push('"');
    }
    if forms.len() > 1 {
        query.push(')');
    }
    query
}

pub fn auto_categorize(name: &str, description: &str, tags: Option<&str>) -> Option<String> {
    let text = format!("{name} {description} {}", tags.unwrap_or("")).to_lowercase();
    let rules: &[(&[&str], &str)] = &[
        (
            &[
                "security",
                "owasp",
                "vulnerability",
                "auth",
                "injection",
                "xss",
            ],
            "security",
        ),
        (&["agent", "llm", "prompt", "mcp", "embedding", "rag"], "ai"),
        (
            &[
                "react",
                "vue",
                "frontend",
                "css",
                "ui",
                "component",
                "tailwind",
            ],
            "dev",
        ),
        (
            &["python", "rust", "go ", "java ", "kotlin", "swift"],
            "dev",
        ),
        (
            &["docker", "kubernetes", "k8s", "deploy", "ci/cd", "devops"],
            "ops",
        ),
        (
            &["database", "postgres", "redis", "sql", "migration"],
            "data",
        ),
        (
            &["test", "debug", "lint", "review", "quality", "coverage"],
            "quality",
        ),
        (
            &["hook", "skill", "workflow", "automation", "productivity"],
            "meta",
        ),
        (&["seo", "marketing", "content", "analytics"], "creative"),
    ];
    for (keywords, cat) in rules {
        if keywords.iter().any(|kw| text.contains(kw)) {
            return Some(cat.to_string());
        }
    }
    None
}

pub fn auto_topics(name: &str, description: &str, tags: Option<&str>) -> Option<String> {
    let text = format!("{name} {description} {}", tags.unwrap_or("")).to_lowercase();
    let rules: &[(&[&str], &str)] = &[
        (
            &[
                "security",
                "owasp",
                "vulnerability",
                "auth",
                "injection",
                "xss",
                "audit",
            ],
            "security",
        ),
        (
            &[
                "frontend",
                "css",
                "ui",
                "component",
                "tailwind",
                "html",
                "dom",
            ],
            "frontend",
        ),
        (
            &[
                "backend", "server", "api", "rest", "graphql", "express", "endpoint",
            ],
            "backend",
        ),
        (
            &[
                "mobile",
                "ios",
                "android",
                "flutter",
                "react-native",
                "swiftui",
            ],
            "mobile",
        ),
        (&["cli", "terminal", "command-line", "shell", "clap"], "cli"),
        (&["agent", "llm", "prompt", "embedding", "rag", "ai"], "ai"),
        (&["mcp", "tool_use", "stdio", "transport"], "mcp"),
        (
            &["test", "jest", "pytest", "kotest", "coverage", "tdd"],
            "testing",
        ),
        (
            &[
                "docker",
                "kubernetes",
                "k8s",
                "deploy",
                "ci",
                "devops",
                "helm",
            ],
            "devops",
        ),
        (
            &[
                "database",
                "postgres",
                "redis",
                "sql",
                "migration",
                "sqlite",
                "mongo",
            ],
            "database",
        ),
        (
            &[
                "design",
                "figma",
                "typography",
                "color",
                "layout",
                "inkwell",
            ],
            "design",
        ),
        (
            &["animation", "gsap", "motion", "transition", "scroll"],
            "animation",
        ),
        (
            &["accessibility", "a11y", "wcag", "aria", "screen-reader"],
            "a11y",
        ),
        (
            &[
                "performance",
                "optimize",
                "bundle",
                "lazy",
                "cache",
                "profil",
            ],
            "performance",
        ),
        (
            &["kotlin", "jetpack", "compose", "coroutine", "gradle"],
            "kotlin",
        ),
        (&["rust", "cargo", "borrow", "lifetime", "unsafe"], "rust"),
        (
            &["python", "pip", "django", "fastapi", "flask", "ruff"],
            "python",
        ),
        (&["flutter", "dart", "widget", "pubspec"], "flutter"),
        (
            &["cloudflare", "workers", "wrangler", "pages", "r2", "d1"],
            "cloudflare",
        ),
        (
            &["react", "jsx", "tsx", "hook", "useState", "nextjs", "remix"],
            "react",
        ),
    ];
    let mut topics = Vec::new();
    for (keywords, topic) in rules {
        if keywords.iter().any(|kw| text.contains(kw)) {
            topics.push(*topic);
        }
    }
    if topics.is_empty() {
        None
    } else {
        Some(topics.join(","))
    }
}

pub fn compute_quality_score(skill: &SkillRow) -> i32 {
    let mut score = 0i32;
    if !skill.name.is_empty() {
        score += 10;
    }
    if skill.description.len() > 10 {
        score += 15;
    }
    if skill.tags.as_ref().is_some_and(|t| !t.is_empty()) {
        score += 10;
    }
    if skill.triggers.as_ref().is_some_and(|t| {
        let count = t.split([';', ',']).filter(|s| !s.trim().is_empty()).count();
        count >= 3
    }) {
        score += 20;
    }
    if skill.content.as_ref().is_some_and(|c| c.len() > 100) {
        score += 15;
    }
    if skill.source_url.as_ref().is_some_and(|u| !u.is_empty()) {
        score += 10;
    }
    // sanitization: 10pts if content has no injection warnings
    if let Some(content) = &skill.content {
        let (_, warnings) = crate::sanitize::sanitize_skill_content(content);
        if warnings.is_empty() {
            score += 10;
        }
    } else {
        score += 10;
    }
    score
}

pub struct HealthResult {
    pub db_size_bytes: u64,
    pub table_count: usize,
    pub fts_ok: bool,
    pub skill_count: usize,
    pub issues: Vec<String>,
}

pub struct StatsResult {
    pub total: usize,
    pub with_content: usize,
    pub avg_quality: f64,
    pub min_quality: i32,
    pub max_quality: i32,
    pub top3: Vec<(String, i32)>,
    pub sources: Vec<(String, usize)>,
    pub db_bytes: u64,
}

pub struct UsageReport {
    pub most_used: Vec<(String, i32)>,
    pub total_loads: i64,
    pub never_used: usize,
    pub recent_ops: Vec<(String, String, String)>,
}

#[derive(Serialize, Deserialize)]
pub struct SkillExport {
    pub full_name: String,
    pub name: String,
    pub source_id: String,
    pub description: String,
    pub tags: Option<String>,
    pub triggers: Option<String>,
    pub source_url: Option<String>,
    pub quality_score: i32,
    #[serde(default = "default_component_type")]
    pub component_type: String,
    pub category: Option<String>,
    pub topics: Option<String>,
}

fn default_component_type() -> String {
    "skill".into()
}

pub struct SkillRow {
    pub full_name: String,
    pub name: String,
    pub source_id: String,
    pub description: String,
    pub tags: Option<String>,
    pub triggers: Option<String>,
    pub source_url: Option<String>,
    pub content: Option<String>,
    pub quality_score: i32,
    pub component_type: String,
    pub category: Option<String>,
    pub topics: Option<String>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode=WAL;
PRAGMA foreign_keys=ON;

CREATE TABLE IF NOT EXISTS skills (
    full_name    TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    source_id    TEXT NOT NULL,
    parent_name  TEXT,
    description  TEXT NOT NULL,
    tags         TEXT,
    triggers     TEXT,
    source_url   TEXT,
    install_cmd  TEXT,
    content      TEXT,
    content_hash TEXT,
    quality_score INTEGER DEFAULT 0,
    installed    INTEGER DEFAULT 0,
    install_path TEXT,
    pinned       INTEGER DEFAULT 0,
    deprecated   INTEGER DEFAULT 0,
    deprecated_by TEXT,
    requires_mcp TEXT,
    added_at     TEXT DEFAULT (datetime('now')),
    updated_at   TEXT,
    last_used    TEXT,
    use_count    INTEGER DEFAULT 0,
    disk_bytes   INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS profiles (
    profile_name TEXT,
    skill_name   TEXT REFERENCES skills(full_name) ON DELETE CASCADE,
    added_at     TEXT DEFAULT (datetime('now')),
    PRIMARY KEY (profile_name, skill_name)
);

CREATE TABLE IF NOT EXISTS config (
    key   TEXT PRIMARY KEY,
    value TEXT
);

INSERT OR IGNORE INTO config VALUES ('active_profile', 'default');

CREATE TABLE IF NOT EXISTS project_cache (
    project_path TEXT,
    skill_name   TEXT REFERENCES skills(full_name) ON DELETE CASCADE,
    matched_at   TEXT DEFAULT (datetime('now')),
    source       TEXT DEFAULT 'search',
    PRIMARY KEY (project_path, skill_name)
);

CREATE TABLE IF NOT EXISTS skill_embeddings (
    full_name  TEXT PRIMARY KEY REFERENCES skills(full_name) ON DELETE CASCADE,
    embedding  BLOB NOT NULL,
    model      TEXT DEFAULT 'all-minilm',
    created_at TEXT DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS operation_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    op_type    TEXT NOT NULL,
    skill_name TEXT NOT NULL,
    old_data   TEXT,
    new_data   TEXT,
    created_at TEXT DEFAULT (datetime('now'))
);
"#;

const SEARCH_INDEX_SCHEMA: &str = "
CREATE VIRTUAL TABLE skills_fts USING fts5(
    name, description, tags, triggers,
    content='skills',
    content_rowid='rowid',
    tokenize='unicode61'
);
";

#[cfg(test)]
mod tests {
    use super::*;

    fn test_skill(full_name: &str, name: &str, desc: &str, content: Option<&str>) -> SkillRow {
        SkillRow {
            full_name: full_name.into(),
            name: name.into(),
            source_id: full_name.rsplit('@').next().unwrap_or("local").into(),
            description: desc.into(),
            tags: None,
            triggers: None,
            source_url: None,
            content: content.map(|s| s.into()),
            quality_score: 0,
            component_type: "skill".into(),
            category: None,
            topics: None,
        }
    }

    #[test]
    fn test_open_in_memory() {
        let db = Database::open_in_memory().unwrap();
        let results = db.list_all().unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_add_and_search() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            full_name: "react-patterns@vercel".into(),
            name: "react-patterns".into(),
            source_id: "vercel".into(),
            description: "React component patterns and best practices".into(),
            tags: Some("react,frontend,components".into()),
            triggers: Some("building React components, hook patterns, state management".into()),
            source_url: None,
            content: Some("# React Patterns\nUse these patterns...".into()),
            quality_score: 75,
            component_type: "skill".into(),
            category: Some("dev".into()),
            topics: None,
        })
        .unwrap();

        let results = db.search("react component", 5).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].full_name, "react-patterns@vercel");
    }

    #[test]
    fn test_search_requires_more_than_incidental_overlap() {
        let db = Database::open_in_memory().unwrap();
        for (name, description) in [
            (
                "go-scheduler",
                "Troubleshoot goroutine scheduling in Go programs",
            ),
            ("rust-cli", "Build command-line tools in Rust"),
            ("css-layout", "Align page sections and layout composition"),
        ] {
            db.add_skill(&test_skill(
                &format!("{name}@local"),
                name,
                description,
                None,
            ))
            .unwrap();
        }

        for query in [
            "go fish habitat and diet",
            "rust corrosion",
            "rust rusting corrosion",
            "rust-cli rust corrosion",
            "GraphQL federation and composition",
            "swimming champion (and) for the country",
        ] {
            assert!(
                db.hybrid_search(query, None, 5).unwrap().is_empty(),
                "{query}"
            );
            assert!(
                db.search_filtered(query, 5, Some("local"), None)
                    .unwrap()
                    .is_empty(),
                "{query}"
            );
        }
        assert_eq!(
            db.search("Go", 5).unwrap()[0].full_name,
            "go-scheduler@local"
        );
        assert_eq!(
            db.search("rust-cli", 5).unwrap()[0].full_name,
            "rust-cli@local"
        );
        let ids = |query| {
            db.search(query, 5)
                .unwrap()
                .into_iter()
                .map(|row| row.full_name)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("rust-cli rust"), ["rust-cli@local"]);
        db.add_skill(&test_skill(
            "rust-style@local",
            "rust-style",
            "Patterns for consistent Rust formatting",
            None,
        ))
        .unwrap();
        assert_eq!(ids("rust formatting rust-cli"), ["rust-style@local"]);
    }

    #[test]
    fn test_search_keeps_unrelated_words_distinct() {
        let db = Database::open_in_memory().unwrap();
        for (name, description) in [
            ("types", "generics"),
            ("overview", "general"),
            ("creation", "generate"),
            ("bulletin", "news"),
            ("novelty", "new"),
            ("movement", "animation"),
            ("creature", "animal"),
            ("messaging", "communication"),
            ("neighborhood", "community"),
            ("dataframes", "pandas"),
            ("bamboo", "panda"),
            ("planning", "logistics"),
            ("regression", "logistic"),
            ("desktop", "windows"),
            ("opening", "window"),
            ("framework", "rails"),
            ("track", "rail"),
            ("identifier", "api2"),
            ("identifiers", "api2s"),
            ("eatery", "café"),
            ("eateries", "cafés"),
            ("misspelling", "deploies"),
            ("release", "deploys"),
        ] {
            db.add_skill(&test_skill(name, name, description, None))
                .unwrap();
        }

        for (query, expected) in [
            ("generics", "types"),
            ("news", "bulletin"),
            ("new", "novelty"),
            ("general", "overview"),
            ("generate", "creation"),
            ("animation", "movement"),
            ("animal", "creature"),
            ("communication", "messaging"),
            ("community", "neighborhood"),
            ("pandas", "dataframes"),
            ("panda", "bamboo"),
            ("logistics", "planning"),
            ("logistic", "regression"),
            ("windows", "desktop"),
            ("window", "opening"),
            ("rails", "framework"),
            ("rail", "track"),
            ("api2", "identifier"),
            ("api2s", "identifiers"),
            ("café", "eatery"),
            ("cafés", "eateries"),
            ("deploy", "release"),
        ] {
            let names = db.search(query, 5).unwrap();
            assert_eq!(
                names
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>(),
                [expected],
                "{query}"
            );
        }
    }

    #[test]
    fn test_search_does_not_expand_unrelated_plural_spellings() {
        for (query, description) in [
            ("release notes", "Do not use for release automation"),
            ("dark themes", "apply them to dark mode components"),
            ("plan control", "Kubernetes control planes"),
            ("modes", "Install a game mod"),
            ("hooks uses", "Contact us hooks"),
            ("ios app", "Socket.io realtime server"),
            ("ios", "Socket.io realtime server"),
            ("io server", "iOS app builds"),
            ("io", "iOS app builds"),
            ("go", "when a build goes wrong"),
            ("go", "Interactive gos archive"),
            ("cases", "CAS single sign-on"),
            ("cas", "Ticket cases"),
        ] {
            let db = Database::open_in_memory().unwrap();
            db.add_skill(&test_skill("target", "target", description, None))
                .unwrap();

            let results = db.search(query, 5).unwrap();

            assert!(results.is_empty(), "{query:?} matched {description:?}");
        }
    }

    #[test]
    fn test_search_matches_regular_plurals_in_both_directions() {
        for (singular, plural) in [
            ("skill", "skills"),
            ("database", "databases"),
            ("case", "cases"),
            ("cache", "caches"),
            ("box", "boxes"),
            ("class", "classes"),
            ("patch", "patches"),
            ("index", "indexes"),
            ("query", "queries"),
            ("dependency", "dependencies"),
            ("cookie", "cookies"),
            ("api", "apis"),
            ("cli", "clis"),
            ("deploy", "deploys"),
            ("generic", "generics"),
            ("bus", "buses"),
            ("s3-bucket", "s3-buckets"),
        ] {
            for (indexed, query) in [(singular, plural), (plural, singular)] {
                let db = Database::open_in_memory().unwrap();
                db.add_skill(&test_skill("target", "target", indexed, None))
                    .unwrap();
                db.add_skill(&test_skill("distractor", "distractor", "depend", None))
                    .unwrap();

                for query in [
                    query.to_owned(),
                    format!("{query} {indexed}"),
                    format!("{indexed} {query}"),
                ] {
                    let results = db.search(&query, 5).unwrap();
                    assert_eq!(
                        results
                            .iter()
                            .map(|row| row.name.as_str())
                            .collect::<Vec<_>>(),
                        ["target"],
                        "indexed {indexed}, searched {query}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_search_matches_plural_variants_in_multiword_queries() {
        let db = Database::open_in_memory().unwrap();
        for (name, description) in [
            ("tuning", "Postgres database tuning"),
            ("design", "Design REST apis"),
            ("storage", "Manage browser cookies"),
            ("objects", "List s3-buckets and objects"),
        ] {
            db.add_skill(&test_skill(name, name, description, None))
                .unwrap();
        }

        for (query, expected) in [
            ("postgres databases", &["tuning"][..]),
            ("rest api", &["design"]),
            ("browser cookie", &["storage"]),
            ("s3-bucket", &["objects"]),
        ] {
            let results = db.search(query, 5).unwrap();
            assert_eq!(
                results
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "{query}"
            );
        }
    }

    #[test]
    fn test_search_repeated_plural_forms_are_order_independent() {
        let db = Database::open_in_memory().unwrap();
        for (name, description) in [
            ("release", "deploys app"),
            ("purchase", "buys app"),
            ("misspelling", "deploies app"),
            ("alternative", "deployes app"),
            ("ambiguous", "deployses app"),
        ] {
            db.add_skill(&test_skill(name, name, description, None))
                .unwrap();
        }

        for (singular, plural, expected) in [
            ("deploy", "deploys", &["release"][..]),
            ("buy", "buys", &["purchase"]),
        ] {
            for query in [
                format!("{singular} {plural}"),
                format!("{plural} {singular}"),
            ] {
                let results = db.search(&query, 5).unwrap();
                let mut names: Vec<_> = results.iter().map(|row| row.name.as_str()).collect();
                names.sort_unstable();
                assert_eq!(names, expected, "{query}");
            }
        }
    }

    #[test]
    fn test_search_at_query_limit_avoids_repeated_evidence_lookups() {
        use std::time::{Duration, Instant};

        let db = Database::open_in_memory().unwrap();
        let words: Vec<_> = (0..20).map(|n| format!("w{n}")).collect();
        let compound = words.join("-");
        let mut query = format!("{} {compound}", words.join(" "));
        for n in 0..95 {
            query.push_str(&format!(" topic{n:03}"));
        }
        query.push_str(&"x".repeat(MAX_SEARCH_QUERY_BYTES - query.len()));
        assert_eq!(query.len(), MAX_SEARCH_QUERY_BYTES);

        // The individual words also match, but are not independent evidence
        // when the compound matches. Only the target has another group hit.
        for n in 0..500 {
            let name = format!("fixture{n}");
            db.add_skill_no_rebuild(&test_skill(&name, &name, &compound, None))
                .unwrap();
        }
        db.add_skill_no_rebuild(&test_skill(
            "target",
            "target",
            &format!("{compound} topic000"),
            None,
        ))
        .unwrap();
        db.rebuild_fts().unwrap();

        let start = Instant::now();
        let results = db.search(&query, 5).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(
            results
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["target"]
        );
        assert!(elapsed < Duration::from_secs(2), "search took {elapsed:?}");
    }

    #[test]
    fn test_search_rejects_overlong_query() {
        let db = Database::open_in_memory().unwrap();
        // A UTF-8 query can exceed the byte budget while staying under 1,000 characters.
        let query = "é".repeat(MAX_SEARCH_QUERY_BYTES / 2 + 1);
        assert!(matches!(db.search(&query, 5), Err(DbError::InvalidData(_))));
    }

    #[test]
    fn test_search_filters_before_deduplicating_skills() {
        let db = Database::open_in_memory().unwrap();
        for source in ["alpha", "beta"] {
            db.add_skill(&test_skill(
                &format!("migration@{source}"),
                "migration",
                "Safely perform schema migrations without downtime",
                None,
            ))
            .unwrap();
        }

        for (source, exclude) in [(Some("beta"), None), (None, Some("alpha"))] {
            let results = db
                .search_filtered("schema migrations", 1, source, exclude)
                .unwrap();
            assert_eq!(results[0].full_name, "migration@beta");
        }
    }

    #[test]
    fn test_search_excludes_unrelated_embeddings_without_losing_semantic_hits() {
        let db = Database::open_in_memory().unwrap();
        for (name, vector) in [
            ("related", &[1.0, 0.0][..]),
            ("orthogonal", &[0.0, 1.0][..]),
            ("opposite", &[-1.0, 0.0][..]),
            ("wrong-dimension", &[1.0][..]),
        ] {
            let full_name = format!("{name}@local");
            db.add_skill(&test_skill(&full_name, name, name, None))
                .unwrap();
            db.store_embedding(&full_name, &crate::embed::embedding_to_bytes(vector))
                .unwrap();
        }

        let results = db
            .hybrid_search("no lexical overlap", Some(&[1.0, 0.0]), 5)
            .unwrap();
        assert_eq!(
            results
                .iter()
                .map(|row| row.full_name.as_str())
                .collect::<Vec<_>>(),
            ["related@local"]
        );
        assert!(db
            .hybrid_search("no lexical overlap", Some(&[0.0; 3]), 5)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn test_search_migrates_porter_index_once_and_preserves_results() {
        let db = Database {
            conn: Connection::open_in_memory().unwrap(),
        };
        db.conn.execute_batch(SCHEMA).unwrap();
        db.conn
            .execute_batch(
                "CREATE VIRTUAL TABLE skills_fts USING fts5(
                 name, description, tags, triggers, content='skills', content_rowid='rowid',
                 tokenize='porter unicode61'
             );
             INSERT INTO skills (full_name, name, source_id, description)
             VALUES ('cache@local', 'cache', 'local', 'Cache dependencies and generate outputs');
             INSERT INTO skills_fts(skills_fts) VALUES('rebuild');",
            )
            .unwrap();

        db.migrate().unwrap();
        assert!(db.search("generics", 5).unwrap().is_empty());
        assert_eq!(
            db.search("cache dependency", 5).unwrap()[0].full_name,
            "cache@local"
        );

        // A second migration must not make any schema changes to the plain index.
        let schema_version = || {
            db.conn
                .query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        let version = schema_version();
        db.migrate().unwrap();
        assert_eq!(schema_version(), version);
        assert_eq!(
            db.search("cache dependency", 5).unwrap()[0].full_name,
            "cache@local"
        );
    }

    #[test]
    fn test_search_matches_multiword_inflections() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&test_skill(
            "job-cache@local",
            "job-cache",
            "Cache dependencies for CI jobs",
            None,
        ))
        .unwrap();
        db.add_skill(&test_skill(
            "dependency-audit@local",
            "dependency-audit",
            "Check software dependencies for known issues",
            None,
        ))
        .unwrap();

        let results = db.search("CI dependency on every execution", 5).unwrap();
        assert_eq!(
            results
                .iter()
                .map(|row| row.full_name.as_str())
                .collect::<Vec<_>>(),
            ["job-cache@local"]
        );
    }

    #[test]
    fn test_get_skill() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&test_skill(
            "test-skill@local",
            "test-skill",
            "A test skill",
            Some("body"),
        ))
        .unwrap();

        assert!(db.get_skill("test-skill@local").unwrap().is_some());
        assert!(db.get_skill("nonexistent@x").unwrap().is_none());
    }

    #[test]
    fn test_search_with_special_chars() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&test_skill(
            "test@local",
            "test",
            "A test skill for validation",
            None,
        ))
        .unwrap();
        // FTS operators are not passed through as query syntax.
        assert!(db.search("test OR \"something\"", 5).unwrap().is_empty());
        assert_eq!(
            db.search("TEST and (test)", 5).unwrap()[0].full_name,
            "test@local"
        );
        assert!(db.search("***", 5).unwrap().is_empty());
        assert!(db.search("and (OR) ---", 5).unwrap().is_empty());
    }

    #[test]
    fn test_remove_skill() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&test_skill(
            "removeme@local",
            "removeme",
            "Will be removed",
            None,
        ))
        .unwrap();
        assert!(db.get_skill("removeme@local").unwrap().is_some());
        assert!(db.remove_skill("removeme@local").unwrap());
        assert!(db.get_skill("removeme@local").unwrap().is_none());
        assert!(!db.remove_skill("nonexistent@x").unwrap());
    }

    #[test]
    fn test_quality_scorer() {
        // "short" = 5 chars, desc exists (20pts) but <=50 chars. Total: 20
        let bare = test_skill("x@y", "x", "short", None);
        assert_eq!(compute_quality_score(&bare), 20);

        // name(10) + desc>10(15) + tags(10) + triggers≥3(20) + content>100(15) + url(10) + sanitize(10) = 90
        let full = SkillRow {
            tags: Some("a,b".into()),
            triggers: Some("when building; when debugging; when testing".into()),
            source_url: Some("https://example.com".into()),
            content: Some("# My Skill\n\nThis is a real skill with actual content that is more than one hundred characters long for quality scoring validation purposes.\n".into()),
            ..test_skill("x@y", "x", "A description that is more than ten characters", None)
        };
        assert_eq!(compute_quality_score(&full), 90);

        // empty name + empty desc: sanitize-no-content(10) only
        let empty = SkillRow {
            name: String::new(),
            ..test_skill("@y", "", "", None)
        };
        assert_eq!(compute_quality_score(&empty), 10);
    }

    #[test]
    fn test_export_import_roundtrip() {
        let db1 = Database::open_in_memory().unwrap();
        db1.add_skill(&SkillRow {
            tags: Some("t".into()),
            content: Some("body".into()),
            ..test_skill("a@src", "a", "Skill A", None)
        })
        .unwrap();
        db1.add_skill(&SkillRow {
            triggers: Some("when b".into()),
            ..test_skill("b@src", "b", "Skill B", None)
        })
        .unwrap();

        let json = db1.export_all().unwrap();
        let db2 = Database::open_in_memory().unwrap();
        let imported = db2.import_json(&json).unwrap();
        assert_eq!(imported, 2);
        assert_eq!(db2.list_all().unwrap().len(), 2);
        assert!(db2.get_skill("a@src").unwrap().is_some());
    }

    #[test]
    fn test_health_check() {
        let db = Database::open_in_memory().unwrap();
        let h = db.health_check().unwrap();
        assert!(h.fts_ok);
        assert!(h.issues.is_empty());
        assert_eq!(h.skill_count, 0);
        assert!(h.table_count >= 5);
    }

    #[test]
    fn test_prune_unused() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&test_skill(
            "has-content@local",
            "has-content",
            "keep me",
            Some("body"),
        ))
        .unwrap();
        db.add_skill(&test_skill(
            "no-content@local",
            "no-content",
            "prune me",
            None,
        ))
        .unwrap();
        let dry = db.prune_unused(true).unwrap();
        assert_eq!(dry, vec!["no-content@local"]);
        assert_eq!(db.list_all().unwrap().len(), 2); // dry-run doesn't delete
        let pruned = db.prune_unused(false).unwrap();
        assert_eq!(pruned, vec!["no-content@local"]);
        assert_eq!(db.list_all().unwrap().len(), 1);
        assert!(db.get_skill("has-content@local").unwrap().is_some());
    }

    #[test]
    fn test_add_skill_auto_scores() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            tags: Some("tag".into()),
            triggers: Some("when building; when debugging; when testing".into()),
            source_url: Some("https://x.com".into()),
            content: Some("# Scored Skill\n\nThis is a real skill with actual content that is more than one hundred characters long for quality scoring validation purposes.\n".into()),
            ..test_skill("scored@local", "scored", "A description longer than ten characters", None)
        })
        .unwrap();
        let skill = db.get_skill("scored@local").unwrap().unwrap();
        // name(10) + desc>10(15) + tags(10) + triggers≥3(20) + content>100(15) + url(10) + sanitize(10) = 90
        assert_eq!(skill.quality_score, 90);
    }

    #[test]
    fn test_content_hash_sha256() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            content: Some("test content for hashing".into()),
            ..test_skill("hash-test@local", "hash-test", "hash test", None)
        })
        .unwrap();
        let hash: Option<String> = db
            .conn
            .query_row(
                "SELECT content_hash FROM skills WHERE full_name = ?1",
                params!["hash-test@local"],
                |r| r.get(0),
            )
            .unwrap();
        let hash = hash.expect("content_hash should be set");
        assert_eq!(hash.len(), 64, "SHA-256 hash should be 64 hex chars");
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_update_skill_content() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            content: Some("old content".into()),
            source_url: Some("https://example.com".into()),
            ..test_skill("updatable@local", "updatable", "updatable skill", None)
        })
        .unwrap();
        let skills = db.get_skills_with_source_url().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].0, "updatable@local");

        db.update_skill_content("updatable@local", "new content", "newhash123")
            .unwrap();
        let skill = db.get_skill("updatable@local").unwrap().unwrap();
        assert_eq!(skill.content.unwrap(), "new content");
    }

    #[test]
    fn test_skill_versioning() {
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            content: Some("version 1 content".into()),
            ..test_skill("versioned@local", "versioned", "versioned skill", None)
        })
        .unwrap();

        // Save v1 and update to v2
        db.update_skill_content("versioned@local", "version 2 content", "hash2")
            .unwrap();
        // update_skill_content auto-saves old version

        // Update to v3
        db.update_skill_content("versioned@local", "version 3 content", "hash3")
            .unwrap();

        // Check versions
        let versions = db.list_versions("versioned@local").unwrap();
        assert_eq!(versions.len(), 2, "should have 2 saved versions");
        assert_eq!(versions[0].0, 2); // latest version number
        assert_eq!(versions[1].0, 1); // oldest version number

        // Current content should be v3
        let skill = db.get_skill("versioned@local").unwrap().unwrap();
        assert_eq!(skill.content.unwrap(), "version 3 content");

        // Rollback to v1
        assert!(db.rollback_to_version("versioned@local", 1).unwrap());
        let skill = db.get_skill("versioned@local").unwrap().unwrap();
        assert_eq!(skill.content.unwrap(), "version 1 content");

        // Rollback to nonexistent version
        assert!(!db.rollback_to_version("versioned@local", 99).unwrap());
    }
}
