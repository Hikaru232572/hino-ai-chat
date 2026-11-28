//! Local-only command interpretation and recoverable user decisions.
use super::store::{decode, digest, encode, valid_id};
use super::*;
use crate::{db::Db, models::now};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlCandidate {
    pub target: TargetRef,
    pub content: String,
    pub sources: Vec<SourceRef>,
    pub conversation_id: Option<String>,
    pub changed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CandidateVersion {
    target: TargetRef,
    proof: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlOperation {
    pub applied_targets: Vec<TargetRef>,
    pub restoration_required: bool,
    pub operation_id: String,
    pub bot_id: String,
    pub intent: String,
    pub body: String,
    pub status: String,
    pub revision: i64,
    pub candidates: Vec<ControlCandidate>,
    pub scope_unknown: bool,
    pub receipt: Option<MutationReceipt>,
    pub failure_code: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ControlResolution {
    Restore {
        content: String,
        epistemic: Epistemic,
    },
    Confirm {
        selected: Vec<TargetRef>,
        content: Option<String>,
        epistemic: Option<Epistemic>,
    },
    Relocate {
        query: String,
    },
    Cancel,
}
/// Intentionally narrow grammar. Unrecognized language remains ordinary chat.
pub fn parse_memory_control(text: &str) -> Option<(&'static str, String)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let text = text.strip_prefix("请").unwrap_or(text);
    let (intent, body) = [
        ("不要再记住", "forget"),
        ("纠正之前的记忆", "correct"),
        ("我刚才说错了", "correct"),
        ("更新记忆", "state_change"),
        ("记住", "remember"),
        ("忘记", "forget"),
    ]
    .into_iter()
    .find_map(|(p, k)| text.strip_prefix(p).map(|v| (k, v)))?;
    let explicit = body.trim_start().starts_with(['：', ':']);
    let body = body
        .trim_start_matches(['：', ':', '，', ',', ' '])
        .trim_end_matches(['。', '！', '!'])
        .trim();
    if !explicit
        && (text.contains(['?', '？'])
            || text.ends_with(['吗', '呢'])
            || text.ends_with("了吗")
            || [
                "很正常",
                "需要",
                "意味着",
                "是一种",
                "的时候",
                "会让",
                "很容易",
                "很困难",
                "不代表",
                "是什么意思",
            ]
            .iter()
            .any(|v| body.contains(v)))
    {
        return None;
    }
    if !explicit
        && ["了", "了吗", "吗", "是", "带", "怎么", "为什么"]
            .iter()
            .any(|p| body.starts_with(p))
    {
        return None;
    }
    Some((intent, body.to_owned()))
}
fn vague(text: &str) -> bool {
    text.is_empty()
        || [
            "这件事",
            "那件事",
            "之前那件事",
            "之前的事",
            "这个",
            "那个",
            "刚才那件事",
            "它",
            "这些",
            "这件事情",
            "我说的话",
            "我说的",
            "他说的",
        ]
        .contains(&text)
}
fn nature(text: &str) -> Epistemic {
    if ["扮演", "角色设定"].iter().any(|s| text.contains(s)) {
        Epistemic::Roleplay
    } else if ["假如", "假设", "如果"].iter().any(|s| text.contains(s)) {
        Epistemic::Hypothetical
    } else if ["可能", "也许", "不确定", "好像"]
        .iter()
        .any(|s| text.contains(s))
    {
        Epistemic::Uncertain
    } else if ["计划", "打算", "准备", "将要", "想要"]
        .iter()
        .any(|s| text.contains(s))
    {
        Epistemic::Plan
    } else {
        Epistemic::Asserted
    }
}
fn e(error: impl std::fmt::Display) -> String {
    error.to_string()
}
impl Db {
    fn control_candidates(
        &self,
        bot: &str,
        query: &str,
        intent: &str,
    ) -> std::result::Result<Vec<CandidateVersion>, String> {
        if vague(query) {
            return Ok(vec![]);
        }
        if query.len() > 512 {
            return Err("定位描述过长，请缩短关键词。".into());
        }
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(e)?;
        let terms = super::index::tokens(query)
            .into_iter()
            .filter(|v| v.chars().count() > 1)
            .take(12)
            .collect::<Vec<_>>();
        let mut terms = terms;
        // SQL management lookup retains the literal phrase alongside token aliases.
        terms.push(query.to_lowercase());
        let values = encode(&terms).map_err(e)?;
        let ids=self.conn.prepare("SELECT id FROM memory_items WHERE bot_id=?1 AND status IN ('active','superseded','pending') AND length(content)>0 AND EXISTS(SELECT 1 FROM json_each(?2) WHERE instr(lower(content||' '||coalesce(topic_key,'')),lower(value))>0) ORDER BY row_id DESC LIMIT 30").map_err(e)?.query_map(params![bot,values],|r|r.get::<_,String>(0)).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
        let mut out = vec![];
        for id in ids {
            let m = s.inspect(&scope, &id).map_err(e)?;
            let target = TargetRef::from(m.reference());
            out.push(CandidateVersion {
                proof: self.control_target_proof(bot, &target)?,
                target,
            });
        }
        if ["forget", "correct"].contains(&intent) && out.len() < 30 {
            let ids=self.conn.prepare("SELECT m.id,coalesce(s.revision,1) FROM messages m JOIN conversations c ON c.id=m.conversation_id LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE c.bot_id=?1 AND m.status IN ('complete','stopped') AND coalesce(s.origin,'chat')='chat' AND coalesce(s.ai_allowed,1)=1 AND EXISTS(SELECT 1 FROM json_each(?2) WHERE instr(lower(m.content),lower(value))>0) ORDER BY m.seq DESC LIMIT ?3").map_err(e)?.query_map(params![bot,values,(30-out.len()) as i64],|r|Ok(TargetRef::Message{id:r.get(0)?,revision:r.get(1)?})).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
            for target in ids {
                out.push(CandidateVersion {
                    proof: self.control_target_proof(bot, &target)?,
                    target,
                });
            }
        }
        Ok(out)
    }
    fn control_target_proof(
        &self,
        bot: &str,
        target: &TargetRef,
    ) -> std::result::Result<String, String> {
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(e)?;
        match target {
            TargetRef::Memory { id, revision } => {
                let m = s.inspect(&scope, id).map_err(e)?;
                if m.revision != *revision {
                    return Err("candidate_changed".into());
                }
                let sources = s.sources(&scope, id).map_err(e)?;
                let mut live_versions = vec![];
                for source in &sources {
                    if let Some(mid) = &source.live_message_id {
                        let live:(String,i64,String,bool,bool)=self.conn.query_row("SELECT m.content,coalesce(s.revision,1),m.status,coalesce(s.ai_allowed,1),coalesce(s.evidence_allowed,1) FROM messages m LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.id=?",[mid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).map_err(e)?;
                        live_versions.push((mid, digest(&encode(&live).map_err(e)?)));
                    }
                }
                Ok(digest(&encode(&(m, &sources, live_versions)).map_err(e)?))
            }
            TargetRef::Message { id, revision } => {
                // Local management may inspect temporarily held text; permanent AI bans remain authoritative.
                let row:(String,i64,String,String)=self.conn.query_row("SELECT m.content,coalesce(s.revision,1),m.conversation_id,m.status FROM messages m JOIN conversations c ON c.id=m.conversation_id LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE c.bot_id=? AND m.id=?",params![bot,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(e)?;
                if row.1 != *revision {
                    return Err("candidate_changed".into());
                }
                Ok(digest(&encode(&row).map_err(e)?))
            }
        }
    }
    pub fn memory_control(
        &self,
        bot: &str,
        op: &str,
    ) -> std::result::Result<ControlOperation, String> {
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(e)?;
        let row:(String,String,String,i64,String,Option<String>,Option<String>)=self.conn.query_row("SELECT intent,body,status,revision,candidates_json,receipt_json,failure_code FROM memory_controls WHERE bot_id=? AND operation_id=?",params![bot,op],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).map_err(e)?;
        let snapshots: Vec<CandidateVersion> = decode(&row.4).map_err(e)?;
        let mut candidates = vec![];
        for snap in snapshots {
            let changed = self
                .control_target_proof(bot, &snap.target)
                .map_or(true, |v| v != snap.proof);
            let (content,sources,conversation_id)=match &snap.target {
                TargetRef::Memory{id,..}=> match s.inspect(&scope,id) { Ok(m)=>(m.content,s.sources(&scope,id).map_err(e)?,None),Err(_)=>("对象已移除，请重新定位".into(),vec![],None) },
                TargetRef::Message{id,..}=> self.conn.query_row("SELECT substr(m.content,1,400),m.conversation_id FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.bot_id=? AND m.id=?",params![bot,id],|r|Ok((r.get(0)?,Vec::<SourceRef>::new(),Some(r.get::<_,String>(1)?)))).optional().map_err(e)?.unwrap_or(("原消息已删除，请重新定位".into(),vec![],None)),
            };
            candidates.push(ControlCandidate {
                target: snap.target,
                content,
                sources,
                conversation_id,
                changed,
            });
        }
        // A committed mutation receipt is authoritative even if the process stopped
        // before updating the presentation row. Never execute it twice on restart.
        let rule: Option<(String, Option<String>,Option<String>)> = self
            .conn
            .query_row(
                "SELECT status,result_json,coalesce(confirmation_json,selected_json) FROM memory_rules WHERE bot_id=? AND operation_id=?",
                params![bot, op],
                |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?)),
            )
            .optional()
            .map_err(e)?;
        let receipt = rule
            .as_ref()
            .and_then(|r| r.1.as_ref())
            .or(row.5.as_ref())
            .map(|v| decode(v).map_err(e))
            .transpose()?;
        let status = rule
            .as_ref()
            .filter(|r| ["applied", "cancelled"].contains(&r.0.as_str()))
            .map_or(row.2, |r| r.0.clone());
        let finished = ["applied", "cancelled"].contains(&status.as_str());
        let restoration_required = !finished
            && row.0 == "remember"
            && s.matches_restricted_text(&scope, &row.1).map_err(e)?;
        let applied_targets = if status == "applied" {
            rule.as_ref()
                .and_then(|r| r.2.as_ref())
                .map(|v| decode(v).map_err(e))
                .transpose()?
                .unwrap_or_default()
        } else {
            vec![]
        };
        Ok(ControlOperation {
            applied_targets,
            restoration_required,
            operation_id: op.into(),
            bot_id: bot.into(),
            intent: row.0,
            body: if finished { String::new() } else { row.1 },
            scope_unknown: !finished
                && rule.as_ref().is_none_or(|_| {
                    s.privacy_operation(&scope, op)
                        .map_or(true, |p| p.scope_unknown)
                }),
            status,
            revision: row.3,
            candidates,
            receipt,
            failure_code: if finished { None } else { row.6 },
        })
    }
    pub fn list_memory_controls(
        &self,
        bot: &str,
    ) -> std::result::Result<Vec<ControlOperation>, String> {
        self.memory_store().scope(bot).map_err(e)?;
        // Pending operations are never hidden behind recent completed receipts.
        let ids=self.conn.prepare("SELECT operation_id FROM memory_controls WHERE bot_id=?1 AND (status NOT IN ('applied','cancelled') OR rowid IN (SELECT rowid FROM memory_controls WHERE bot_id=?1 AND status IN ('applied','cancelled') ORDER BY rowid DESC LIMIT 20)) ORDER BY CASE WHEN status IN ('applied','cancelled') THEN 1 ELSE 0 END,rowid DESC").map_err(e)?.query_map([bot],|r|r.get::<_,String>(0)).map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
        ids.iter().map(|id| self.memory_control(bot, id)).collect()
    }
    pub fn interpret_memory_control(
        &self,
        bot: &str,
        conv: Option<&str>,
        op: &str,
        text: &str,
    ) -> std::result::Result<Option<ControlOperation>, String> {
        let Some((intent, body)) = parse_memory_control(text) else {
            return Ok(None);
        };
        valid_id(op).map_err(e)?;
        if text.len() > 32768 {
            return Err("本地操作内容过长，请在人物记忆中分条保存。".into());
        }
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(e)?;
        if let Some(conv) = conv {
            if self.conversation_bot(conv)? != bot {
                return Err("人物与会话不匹配。".into());
            }
        }
        let signature = digest(&encode(&(bot, conv, text)).map_err(e)?);
        let old: Option<String> = self
            .conn
            .query_row(
                "SELECT signature FROM memory_controls WHERE bot_id=? AND operation_id=?",
                params![bot, op],
                |r| r.get(0),
            )
            .optional()
            .map_err(e)?;
        if let Some(old) = old {
            if old != signature {
                return Err("操作ID已用于不同内容。".into());
            }
            return self.memory_control(bot, op).map(Some);
        }
        let mut targets = if intent == "remember" {
            vec![]
        } else {
            self.control_candidates(bot, &body, intent)?
        };
        if intent == "correct" && text.trim().starts_with("我刚才说错了") {
            if let Some(conv) = conv {
                let latest:Option<TargetRef>=self.conn.query_row("SELECT m.id,coalesce(s.revision,1) FROM messages m LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.conversation_id=? AND m.role='user' AND m.status='complete' AND coalesce(s.ai_allowed,1)=1 AND coalesce(s.origin,'chat')='chat' ORDER BY m.seq DESC LIMIT 1",[conv],|r|Ok(TargetRef::Message{id:r.get(0)?,revision:r.get(1)?})).optional().map_err(e)?;
                if let Some(target) = latest {
                    if !targets.iter().any(|t| t.target == target) {
                        targets.insert(
                            0,
                            CandidateVersion {
                                proof: self.control_target_proof(bot, &target)?,
                                target,
                            },
                        );
                        targets.truncate(30);
                    }
                }
            }
        }
        let status = if intent == "forget" {
            "blocked_until_resolution"
        } else {
            "awaiting_confirmation"
        };
        self.conn.execute("INSERT INTO memory_controls(operation_id,bot_id,conversation_ref,signature,intent,body,status,candidates_json,created_at) VALUES(?,?,?,?,?,?,?,?,?)",params![op,bot,conv,signature,intent,body,status,encode(&targets).map_err(e)?,now()]).map_err(e)?;
        if intent == "forget" {
            s.begin_privacy(
                &scope,
                op,
                targets.iter().map(|t| t.target.clone()).collect(),
                true,
            )
            .map_err(e)?;
        }
        if intent == "remember"
            && !s.matches_restricted_text(&scope, &body).map_err(e)?
            && !vague(&body)
            && nature(&body) != Epistemic::Uncertain
            && !body.contains([
                '“', '”', '「', '」', '‘', '’', '"', '\'', '`', '\n', '?', '？',
            ])
            && ![
                "这件",
                "那件",
                "那个",
                "这个",
                "这些",
                "这点",
                "它",
                "刚才",
                "我说的",
                "他说的",
            ]
            .iter()
            .any(|v| body.contains(v))
        {
            // No organizer request: explicit local/manual path works while cloud is off.
            return self
                .resolve_memory_control(
                    bot,
                    op,
                    1,
                    ControlResolution::Confirm {
                        selected: vec![],
                        content: None,
                        epistemic: None,
                    },
                )
                .map(Some);
        }
        self.memory_control(bot, op).map(Some)
    }
    pub fn resolve_memory_control(
        &self,
        bot: &str,
        op: &str,
        revision: i64,
        resolution: ControlResolution,
    ) -> std::result::Result<ControlOperation, String> {
        let current = self.memory_control(bot, op)?;
        if ["applied", "cancelled"].contains(&current.status.as_str()) {
            let decision:Option<String>=self.conn.query_row("SELECT decision_fingerprint FROM memory_controls WHERE bot_id=? AND operation_id=?",params![bot,op],|r|r.get(0)).map_err(e)?;
            if decision.as_deref() != Some(digest(&encode(&resolution).map_err(e)?).as_str()) {
                return Err("操作已提交，不能用同一ID更改已确认范围。".into());
            }
            return Ok(current);
        }
        if revision != current.revision {
            return Err("操作范围已变化，请刷新后重新确认。".into());
        }
        let result = self.apply_control_resolution(&current, resolution);
        if let Err(error) = result {
            let committed = self.memory_control(bot, op)?;
            if ["applied", "cancelled"].contains(&committed.status.as_str()) {
                return Ok(committed);
            }
            // Original protections remain committed; a failed UI write never grants AI access.
            let _=self.conn.execute("UPDATE memory_controls SET status='failed',failure_code='retry_or_relocate',revision=revision+1 WHERE bot_id=? AND operation_id=?",params![bot,op]);
            return Err(error);
        }
        self.memory_control(bot, op)
    }
    fn apply_control_resolution(
        &self,
        current: &ControlOperation,
        resolution: ControlResolution,
    ) -> std::result::Result<(), String> {
        let bot = &current.bot_id;
        let op = &current.operation_id;
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(e)?;
        match resolution {
            ControlResolution::Restore { content, epistemic } => {
                if current.intent != "remember" || vague(content.trim()) {
                    return Err("请通过新的明确记住操作确认具体内容。".into());
                }
                let resolution = ControlResolution::Restore {
                    content: content.clone(),
                    epistemic,
                };
                self.conn.execute("UPDATE memory_controls SET decision_fingerprint=? WHERE bot_id=? AND operation_id=?",params![digest(&encode(&resolution).map_err(e)?),bot,op]).map_err(e)?;
                let mut draft = MemoryDraft::fact(&content, vec![]);
                draft.epistemic = if epistemic == Epistemic::Asserted {
                    nature(&content)
                } else {
                    epistemic
                };
                draft.algorithm_version = "explicit-restored-v1".into();
                let receipt = s
                    .apply_user_mutation(
                        &scope,
                        UserMutation::Restore {
                            operation_id: op.clone(),
                            draft,
                        },
                    )
                    .map_err(e)?;
                self.conn.execute("UPDATE memory_controls SET status='applied',body='',receipt_json=?,failure_code=NULL,revision=revision+1 WHERE bot_id=? AND operation_id=?",params![encode(&receipt).map_err(e)?,bot,op]).map_err(e)?;
            }
            ControlResolution::Cancel => {
                self.conn.execute("UPDATE memory_controls SET decision_fingerprint=? WHERE bot_id=? AND operation_id=?",params![digest(&encode(&ControlResolution::Cancel).map_err(e)?),bot,op]).map_err(e)?;
                if current.intent == "forget" {
                    match s.cancel_privacy(&scope, op) {
                        Ok(_) => {}
                        Err(MemoryError::NotFound) => {}
                        Err(error) => return Err(e(error)),
                    }
                }
                self.conn.execute("UPDATE memory_controls SET status='cancelled',body='',failure_code=NULL,revision=revision+1 WHERE bot_id=? AND operation_id=?",params![bot,op]).map_err(e)?;
            }
            ControlResolution::Relocate { query } => {
                let targets = self.control_candidates(bot, &query, &current.intent)?;
                if current.intent == "forget" {
                    match s.privacy_operation(&scope, op) {
                        Ok(p) => {
                            s.revise_privacy(
                                &scope,
                                op,
                                p.revision,
                                targets.iter().map(|t| t.target.clone()).collect(),
                                true,
                            )
                            .map_err(e)?;
                        }
                        Err(MemoryError::NotFound) => {
                            s.begin_privacy(
                                &scope,
                                op,
                                targets.iter().map(|t| t.target.clone()).collect(),
                                true,
                            )
                            .map_err(e)?;
                        }
                        Err(error) => return Err(e(error)),
                    }
                }
                self.conn.execute("UPDATE memory_controls SET body=?,candidates_json=?,status=?,failure_code=NULL,revision=revision+1 WHERE bot_id=? AND operation_id=?",params![query,encode(&targets).map_err(e)?,if current.intent=="forget"{"blocked_until_resolution"}else{"awaiting_confirmation"},bot,op]).map_err(e)?;
            }
            ControlResolution::Confirm {
                selected,
                content,
                epistemic,
            } => {
                let snapshots:String=self.conn.query_row("SELECT candidates_json FROM memory_controls WHERE bot_id=? AND operation_id=?",params![bot,op],|r|r.get(0)).map_err(e)?;
                let snapshots: Vec<CandidateVersion> = decode(&snapshots).map_err(e)?;
                for target in &selected {
                    let snap = snapshots
                        .iter()
                        .find(|s| s.target == *target)
                        .ok_or("请选择当前范围内的候选。")?;
                    if self.control_target_proof(bot, target)? != snap.proof {
                        return Err("候选或来源已变化，请重新定位并确认。".into());
                    }
                }
                self.conn.execute("UPDATE memory_controls SET decision_fingerprint=? WHERE bot_id=? AND operation_id=?",params![digest(&encode(&ControlResolution::Confirm{selected:selected.clone(),content:content.clone(),epistemic}).map_err(e)?),bot,op]).map_err(e)?;
                let receipt = if current.intent == "forget" {
                    s.confirm_privacy(&scope, op, selected).map_err(e)?
                } else {
                    let text = content.unwrap_or_else(|| current.body.clone());
                    if vague(text.trim()) {
                        return Err("请填写具体事实，不能使用不明指代。".into());
                    }
                    let mut draft = MemoryDraft::fact(&text, vec![]);
                    let inferred = nature(&text);
                    draft.epistemic = epistemic
                        .filter(|v| *v != Epistemic::Asserted)
                        .unwrap_or(inferred);
                    draft.algorithm_version = "explicit-local-v1".into();
                    let mutation = if current.intent == "remember" {
                        if !selected.is_empty() {
                            return Err("新增记忆不覆盖已有对象。".into());
                        }
                        UserMutation::ConfirmRemember {
                            operation_id: op.clone(),
                            draft,
                        }
                    } else {
                        if selected.len() != 1 {
                            return Err("请准确选择一条旧记忆。".into());
                        }
                        match &selected[0] {
                            TargetRef::Memory { id, revision } => UserMutation::Transition {
                                operation_id: op.clone(),
                                target: MemoryRef {
                                    id: id.clone(),
                                    revision: *revision,
                                },
                                draft,
                                state_change: current.intent == "state_change",
                            },
                            TargetRef::Message { id, revision } if current.intent == "correct" => {
                                UserMutation::CorrectSource {
                                    operation_id: op.clone(),
                                    message_id: id.clone(),
                                    revision: *revision,
                                    draft,
                                }
                            }
                            _ => return Err("状态变化需要选择长期记忆。".into()),
                        }
                    };
                    s.apply_user_mutation(&scope, mutation).map_err(e)?
                };
                self.conn.execute("UPDATE memory_controls SET status='applied',body='',receipt_json=?,failure_code=NULL,revision=revision+1 WHERE bot_id=? AND operation_id=?",params![encode(&receipt).map_err(e)?,bot,op]).map_err(e)?;
            }
        }
        Ok(())
    }
}
