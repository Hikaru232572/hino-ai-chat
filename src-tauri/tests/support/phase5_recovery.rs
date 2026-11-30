//! Recovery protocol for the synthetic acceptance fixtures. No desktop startup integration.
use hino_chat_core::{
    db::Db,
    memory::{MemoryRef, MutationReceipt, PrivacyStatus, UserMutation},
};
use rusqlite::{params, Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const LINEAGE: &str = "phase5:lineage";
const WATERMARK: &str = "phase5:privacy_watermark";

pub fn integrity(path: &Path) -> Result<()> {
    let sql = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = sql.pragma_query_value(None, "quick_check", |row| row.get(0))?;
    if check != "ok"
        || sql
            .prepare("PRAGMA foreign_key_check")?
            .query([])?
            .next()?
            .is_some()
    {
        return Err("failed SQLite integrity check".into());
    }
    Ok(())
}

pub fn select_candidate(sql: &Connection) -> Result<()> {
    if sql.execute("UPDATE manifest SET phase='active', selected='candidate' WHERE phase='ready' AND selected='legacy'", [])? != 1 {
        return Err("unexpected cutover state".into());
    }
    Ok(())
}

pub struct Event {
    number: i64,
    bot: String,
    target: MemoryRef,
}

impl Event {
    fn operation_id(&self) -> String {
        format!("phase5-withdrawal-{}", self.number)
    }

    fn has_applied_receipt(&self, sql: &Connection) -> Result<bool> {
        Ok(sql.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_rules WHERE bot_id=? AND operation_id=?
                           AND kind='delete' AND status='applied' AND result_json IS NOT NULL)",
            params![self.bot, self.operation_id()],
            |row| row.get(0),
        )?)
    }

    pub fn apply(&self, db: &Db) -> Result<MutationReceipt> {
        let store = db.memory_store();
        let scope = store.scope(&self.bot)?;
        let receipt = store.apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: self.operation_id(),
                target: self.target.clone(),
            },
        )?;
        if receipt.status != PrivacyStatus::Applied {
            return Err("withdrawal failed to apply".into());
        }
        Ok(receipt)
    }
}

pub struct Recovery {
    journal: PathBuf,
    lineage: String,
}

pub struct RestoredSnapshot<'a> {
    recovery: &'a Recovery,
    path: PathBuf,
}

impl RestoredSnapshot<'_> {
    pub fn reopen(&self) -> Result<Db> {
        self.recovery.open_candidate(&self.path)
    }
}

impl Recovery {
    pub fn new(root: &Path, lineage: &str) -> Result<Self> {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("synthetic-phase5"))?;
        let journal = root.join("recovery.sqlite");
        let sql = Connection::open(&journal)?;
        sql.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;
            CREATE TABLE manifest(lineage TEXT PRIMARY KEY, phase TEXT NOT NULL,
                selected TEXT NOT NULL, latest INTEGER NOT NULL, snapshot_hash TEXT);
            CREATE TABLE withdrawals(number INTEGER PRIMARY KEY, bot TEXT NOT NULL, target TEXT NOT NULL);")?;
        sql.execute(
            "INSERT INTO manifest VALUES(?1,'ready','legacy',0,NULL)",
            [lineage],
        )?;
        Ok(Self {
            journal,
            lineage: lineage.into(),
        })
    }

    fn journal(&self) -> Result<Connection> {
        integrity(&self.journal)?;
        let sql = Connection::open_with_flags(&self.journal, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        sql.pragma_update(None, "synchronous", "FULL")?;
        Ok(sql)
    }

    pub fn selection(&self) -> Result<(String, String)> {
        Ok(self.journal()?.query_row(
            "SELECT phase,selected FROM manifest WHERE lineage=?",
            [&self.lineage],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    pub fn cutover(&self) -> Result<()> {
        let mut sql = self.journal()?;
        let tx = sql.transaction()?;
        select_candidate(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn initialize(&self, db: &Db) -> Result<()> {
        db.set_setting(LINEAGE, &self.lineage)?;
        db.set_setting(WATERMARK, "0")?;
        Ok(())
    }

    pub fn watermark(&self, db: &Db) -> Result<i64> {
        if db.setting(LINEAGE)?.as_deref() != Some(&self.lineage) {
            return Err("candidate lineage mismatch".into());
        }
        Ok(db
            .setting(WATERMARK)?
            .ok_or("missing candidate watermark")?
            .parse()?)
    }

    pub fn seal_snapshot(&self, path: &Path) -> Result<()> {
        integrity(path)?;
        let hash = format!("{:x}", Sha256::digest(fs::read(path)?));
        if self.journal()?.execute("UPDATE manifest SET snapshot_hash=? WHERE lineage=? AND phase='ready' AND snapshot_hash IS NULL", params![hash, self.lineage])? != 1 {
            return Err("unexpected snapshot seal state".into());
        }
        Ok(())
    }

    pub fn record(&self, bot: &str, target: MemoryRef) -> Result<Event> {
        let mut sql = self.journal()?;
        let tx = sql.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let number = tx.query_row("UPDATE manifest SET latest=latest+1 WHERE lineage=? AND phase='active' RETURNING latest", [&self.lineage], |row| row.get(0))?;
        tx.execute(
            "INSERT INTO withdrawals VALUES(?,?,?)",
            params![number, bot, serde_json::to_string(&target)?],
        )?;
        tx.commit()?;
        Ok(Event {
            number,
            bot: bot.into(),
            target,
        })
    }

    pub fn restore(&self, source: &Path, candidate: &Path) -> Result<(Db, RestoredSnapshot<'_>)> {
        let expected: String = self.journal()?.query_row(
            "SELECT snapshot_hash FROM manifest WHERE lineage=? AND phase='active'",
            [&self.lineage],
            |row| row.get(0),
        )?;
        let bytes = fs::read(source)?;
        if format!("{:x}", Sha256::digest(&bytes)) != expected {
            return Err("snapshot digest mismatch".into());
        }
        use std::io::Write;
        let mut copy = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(candidate)?;
        copy.write_all(&bytes)?;
        copy.sync_all()?;
        drop(copy);
        let restored = RestoredSnapshot {
            recovery: self,
            path: candidate.into(),
        };
        Ok((restored.reopen()?, restored))
    }

    pub fn open_selected(&self) -> Result<Db> {
        self.open_candidate(&self.journal.with_file_name("candidate.sqlite"))
    }

    fn open_candidate(&self, candidate: &Path) -> Result<Db> {
        let mut journal = self.journal()?;
        // No new withdrawal can be registered between the high-water read and successful replay.
        let tx = journal.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let latest: i64 = tx.query_row("SELECT latest FROM manifest WHERE lineage=? AND phase='active' AND selected='candidate'", [&self.lineage], |row| row.get(0))?;
        let mut stmt = tx.prepare("SELECT number,bot,target FROM withdrawals ORDER BY number")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut events = Vec::new();
        for (number, bot, target) in rows {
            if number != events.len() as i64 + 1 {
                return Err("withdrawal journal is discontinuous".into());
            }
            events.push(Event {
                number,
                bot,
                target: serde_json::from_str(&target)?,
            });
        }
        if latest != events.len() as i64 {
            return Err("withdrawal journal does not reach published watermark".into());
        }
        integrity(candidate)?;
        let db = Db::open(candidate)?;
        let watermark = self.watermark(&db)?;
        if !(0..=latest).contains(&watermark) {
            return Err("candidate watermark is outside the journal".into());
        }
        let verification =
            Connection::open_with_flags(candidate, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        for event in &events {
            if event.number <= watermark && !event.has_applied_receipt(&verification)? {
                return Err("candidate watermark has no corresponding applied receipt".into());
            }
            // Also recheck already acknowledged operation signatures through the production API.
            event.apply(&db)?;
            if event.number > watermark {
                if !event.has_applied_receipt(&verification)? {
                    return Err("withdrawal receipt is no longer applied".into());
                }
                db.set_setting(WATERMARK, &event.number.to_string())?;
            }
        }
        Ok(db)
    }
}
