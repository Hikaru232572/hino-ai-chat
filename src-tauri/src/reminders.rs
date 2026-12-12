//! One-shot local desktop reminders. The model never waits for time: SQLite
//! stores the row, a Windows scheduled task (UUID + DB directory only, never
//! reminder text) launches a fresh Hino process that validates the row,
//! atomically marks it fired and shows a dialog with sound.
use crate::{chat::AppState, context::PreparedContext, db::Db, models::*};
use chrono::{DateTime, Local};
use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub message: String,
    pub at: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum ReminderFire {
    Show(Reminder),
    /// Cancelled/fired/failed or missing: the OS task is stale, clean it up.
    Inactive,
    /// Still scheduled but the trigger fired before its time: leave as is.
    NotDue,
}

fn err(_: rusqlite::Error) -> String {
    "本地数据库操作失败；请保留数据文件并重试。".into()
}

const SELECT_REMINDER: &str =
    "SELECT id,bot_id,conversation_id,message,at,status,created_at,updated_at,error FROM reminders";
fn row_to_reminder(row: &Row<'_>) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: row.get(0)?,
        bot_id: row.get(1)?,
        conversation_id: row.get(2)?,
        message: row.get(3)?,
        at: row.get(4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        error: row.get(8)?,
    })
}

impl Db {
    pub fn reminder_data_dir(&self) -> Result<PathBuf, String> {
        self.conn
            .path()
            .and_then(|p| Path::new(p).parent().map(Path::to_path_buf))
            .ok_or_else(|| "提醒需要磁盘数据库。".into())
    }

    pub fn create_reminder(
        &self,
        p: &PreparedContext,
        message: &str,
        at: &str,
    ) -> Result<Reminder, String> {
        self.validate_context(p).map_err(|e| e.to_string())?;
        let time = now();
        let reminder_id = id();
        self.conn
            .execute(
                "INSERT INTO reminders(id,bot_id,conversation_id,message,at,status,privacy_epoch,created_at,updated_at) VALUES(?,?,?,?,?,'creating',?,?,?)",
                params![reminder_id, p.scope.id(), p.conversation, message, at, p.versions.privacy_epoch, time, time],
            )
            .map_err(err)?;
        Ok(Reminder {
            id: reminder_id,
            bot_id: p.scope.id().into(),
            conversation_id: p.conversation.clone(),
            message: message.into(),
            at: at.into(),
            status: "creating".into(),
            created_at: time.clone(),
            updated_at: time,
            error: None,
        })
    }

    pub fn list_reminders(&self, bot: &str) -> Result<Vec<Reminder>, String> {
        let mut st = self
            .conn
            .prepare(&format!(
                "{SELECT_REMINDER} WHERE bot_id=? ORDER BY created_at DESC"
            ))
            .map_err(err)?;
        let rows = st
            .query_map([bot], row_to_reminder)
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        Ok(rows)
    }

    pub fn get_reminder(&self, bot: &str, id: &str) -> Result<Reminder, String> {
        self.conn
            .query_row(
                &format!("{SELECT_REMINDER} WHERE bot_id=? AND id=?"),
                params![bot, id],
                row_to_reminder,
            )
            .optional()
            .map_err(err)?
            .ok_or_else(|| "未找到该提醒，或提醒不属于当前人物。".into())
    }

    pub fn set_reminder_scheduled(&self, id: &str) -> Result<Reminder, String> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        tx.execute(
            "UPDATE reminders SET status='scheduled',updated_at=? WHERE id=? AND status='creating'",
            params![now(), id],
        )
        .map_err(err)?;
        let reminder = tx
            .query_row(
                &format!("{SELECT_REMINDER} WHERE id=?"),
                [id],
                row_to_reminder,
            )
            .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(reminder)
    }

    pub fn set_reminder_failed(&self, id: &str, error: &str) -> Result<Reminder, String> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        tx.execute(
            "UPDATE reminders SET status='failed',error=?,updated_at=? WHERE id=? AND status='creating'",
            params![error, now(), id],
        )
        .map_err(err)?;
        let reminder = tx
            .query_row(
                &format!("{SELECT_REMINDER} WHERE id=?"),
                [id],
                row_to_reminder,
            )
            .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(reminder)
    }

    pub fn cancel_reminder_row(&self, bot: &str, id: &str) -> Result<Reminder, String> {
        self.conn
            .execute(
                "UPDATE reminders SET status='cancelled',updated_at=? WHERE id=? AND bot_id=? AND status IN ('creating','scheduled')",
                params![now(), id, bot],
            )
            .map_err(err)?;
        self.get_reminder(bot, id)
    }

    pub fn recover_reminders(&self) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE reminders SET status='failed',error='应用意外退出，提醒未完成创建',updated_at=? WHERE status='creating'",
                params![now()],
            )
            .map_err(err)?;
        Ok(())
    }

    fn reminder_scope_valid(
        &self,
        id: &str,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<bool, String> {
        let epoch: Option<i64> = self
            .conn
            .query_row(
                "SELECT privacy_epoch FROM reminders WHERE id=?",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let Some(epoch) = epoch else {
            return Ok(false);
        };
        let current: Option<i64> = self
            .conn
            .query_row(
                "SELECT privacy_epoch FROM bot_memory_state WHERE bot_id=?",
                [bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if current != Some(epoch) {
            return Ok(false);
        }
        let owner: Option<String> = self
            .conn
            .query_row(
                "SELECT bot_id FROM conversations WHERE id=?",
                [conversation_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        Ok(owner.as_deref() == Some(bot_id))
    }

    pub fn fire_reminder_if_due(&self, uuid: &str) -> Result<ReminderFire, String> {
        let Some(reminder) = self
            .conn
            .query_row(
                &format!("{SELECT_REMINDER} WHERE id=?"),
                [uuid],
                row_to_reminder,
            )
            .optional()
            .map_err(err)?
        else {
            return Ok(ReminderFire::Inactive);
        };
        if reminder.status != "scheduled" {
            return Ok(ReminderFire::Inactive);
        }
        let at = DateTime::parse_from_rfc3339(&reminder.at)
            .map_err(|_| "提醒时间记录无效。".to_string())?;
        if at > Local::now() {
            return Ok(ReminderFire::NotDue);
        }
        if !self.reminder_scope_valid(&reminder.id, &reminder.bot_id, &reminder.conversation_id)? {
            self.conn
                .execute(
                    "UPDATE reminders SET status='cancelled',error='提醒上下文已失效',updated_at=? WHERE id=? AND status='scheduled'",
                    params![now(), uuid],
                )
                .map_err(err)?;
            return Ok(ReminderFire::Inactive);
        }
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let changed = tx
            .execute(
                "UPDATE reminders SET status='fired',updated_at=? WHERE id=? AND status='scheduled'",
                params![now(), uuid],
            )
            .map_err(err)?;
        if changed == 0 {
            tx.commit().map_err(err)?;
            return Ok(ReminderFire::Inactive);
        }
        let fired = tx
            .query_row(
                &format!("{SELECT_REMINDER} WHERE id=?"),
                [uuid],
                row_to_reminder,
            )
            .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(ReminderFire::Show(fired))
    }
}

pub fn local_time() -> Value {
    let now = Local::now();
    json!({"now": now.to_rfc3339(), "utc_offset_minutes": now.offset().local_minus_utc() / 60})
}

fn validate_message(message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() || message.chars().count() > 2000 || message.chars().any(char::is_control)
    {
        return Err("提醒内容需为1–2000字，不含换行或控制字符。".into());
    }
    Ok(message.into())
}

fn validate_future_at(at: &str) -> Result<DateTime<chrono::FixedOffset>, String> {
    let parsed = DateTime::parse_from_rfc3339(at).map_err(|_| {
        "提醒时间必须是带时区偏移的RFC3339未来时间，例如 2026-11-02T10:00:00+08:00。".to_string()
    })?;
    if parsed <= Local::now() {
        return Err("提醒时间必须晚于当前时间。".into());
    }
    Ok(parsed)
}

pub(crate) async fn create(
    state: &AppState,
    prepared: &PreparedContext,
    message: &str,
    at: &str,
) -> Result<Reminder, String> {
    let message = validate_message(message)?;
    let parsed = validate_future_at(at)?;
    let at = parsed.to_rfc3339();
    let reminder = state.with_db(|db| db.create_reminder(prepared, &message, &at))?;
    let data_dir = state.with_db(|db| db.reminder_data_dir())?;
    let exe = std::env::current_exe().map_err(|e| format!("无法确定 Hino 程序路径：{e}"))?;
    if let Err(error) = register_os_task(&exe, &reminder.id, &data_dir, &parsed).await {
        let failed = state.with_db(|db| db.set_reminder_failed(&reminder.id, &error))?;
        return Err(format!(
            "系统提醒注册失败：{error}（提醒已记录为 failed，ID {}）",
            failed.id
        ));
    }
    state.with_db(|db| db.set_reminder_scheduled(&reminder.id))
}

pub(crate) fn cancel(state: &AppState, bot: &str, id: &str) -> Result<Reminder, String> {
    let reminder = state.with_db(|db| db.cancel_reminder_row(bot, id))?;
    unregister_os_task(id)?;
    Ok(reminder)
}

#[tauri::command]
pub fn list_reminders(
    state: tauri::State<'_, AppState>,
    bot_id: String,
) -> Result<Vec<Reminder>, String> {
    state.with_db(|db| db.list_reminders(&bot_id))
}

#[tauri::command]
pub fn cancel_reminder(
    state: tauri::State<'_, AppState>,
    bot_id: String,
    id: String,
) -> Result<Reminder, String> {
    cancel(&state, &bot_id, &id)
}

fn ps_single(value: &str) -> String {
    value.replace('\'', "''")
}

pub(crate) fn task_name(uuid: &str) -> String {
    format!("Hino-Reminder-{uuid}")
}

/// The scheduled task stores only the UUID and the DB directory; reminder
/// text never enters the command. Paths are single-quote escaped for
/// PowerShell and the data directory is double-quoted for Windows argv
/// parsing.
pub(crate) fn register_command(
    exe: &Path,
    uuid: &str,
    data_dir: &Path,
    at: &DateTime<chrono::FixedOffset>,
) -> String {
    let rounded = if at.timestamp_subsec_nanos() == 0 {
        *at
    } else {
        *at + chrono::Duration::seconds(1)
    };
    let at_local = rounded
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    format!(
        concat!(
            "$ErrorActionPreference='Stop';\n",
            "$action=New-ScheduledTaskAction -Execute '{exe}' -Argument '--hino-reminder {uuid} --reminder-data-dir \"{dir}\"';\n",
            "$trigger=New-ScheduledTaskTrigger -Once -At ([datetime]'{at}');\n",
            "$settings=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero);\n",
            "$principal=New-ScheduledTaskPrincipal -UserId \"$env:USERDOMAIN\\$env:USERNAME\" -LogonType Interactive -RunLevel Limited;\n",
            "Register-ScheduledTask -TaskName '{name}' -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null;\n",
        ),
        exe = ps_single(&exe.to_string_lossy()),
        uuid = uuid,
        dir = ps_single(&data_dir.to_string_lossy()),
        at = at_local,
        name = task_name(uuid),
    )
}

pub(crate) fn unregister_command(uuid: &str) -> String {
    format!(
        concat!(
            "$ErrorActionPreference='Stop';\n",
            "Unregister-ScheduledTask -TaskName '{name}' -Confirm:$false;\n",
        ),
        name = task_name(uuid),
    )
}

async fn register_os_task(
    exe: &Path,
    uuid: &str,
    data_dir: &Path,
    at: &DateTime<chrono::FixedOffset>,
) -> Result<(), String> {
    let command = register_command(exe, uuid, data_dir, at);
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let output = cmd
        .output()
        .await
        .map_err(|e| format!("无法启动 PowerShell：{e}"))?;
    if !output.status.success() {
        return Err(format!(
            "任务计划程序注册失败：{}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(800)
                .collect::<String>()
        ));
    }
    Ok(())
}

pub(crate) fn unregister_os_task(uuid: &str) -> Result<(), String> {
    let command = unregister_command(uuid);
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("无法启动 PowerShell：{e}"))?;
    if !output.status.success() {
        return Err(format!(
            "任务计划程序取消失败：{}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(800)
                .collect::<String>()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn show_dialog(bot_name: &str, at: &str, message: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONWARNING, MB_OK, MB_TOPMOST,
    };
    unsafe { MessageBeep(0xFFFFFFFF) };
    let text = format!("人物：{bot_name}\n原定时间：{at}\n显示时间：{}\n内容：{message}", Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let title: Vec<u16> = "Hino提醒"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let body: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // MESSAGEBOX_RESULT 0 means the dialog could not be displayed.
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_TOPMOST,
        )
    };
    if result == 0 {
        return Err(format!(
            "无法显示提醒弹窗：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn show_dialog(_: &str, _: &str, _: &str) -> Result<(), String> {
    Err("提醒弹窗仅支持 Windows。".into())
}

/// Reminder-mode entry called from main before the Tauri single-instance
/// plugin or window setup: the scheduled task launches this binary with
/// `--hino-reminder <UUID> --reminder-data-dir <DB directory>`. Returns
/// Ok(false) when the arguments are not reminder mode.
pub fn run_reminder_mode(args: &[String]) -> Result<bool, String> {
    let mut uuid = None;
    let mut data_dir = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--hino-reminder" => {
                index += 1;
                uuid = args.get(index).cloned();
            }
            "--reminder-data-dir" => {
                index += 1;
                data_dir = args.get(index).cloned();
            }
            _ => {}
        }
        index += 1;
    }
    let (Some(uuid), Some(data_dir)) = (uuid, data_dir) else {
        if args
            .iter()
            .any(|a| a == "--hino-reminder" || a == "--reminder-data-dir")
        {
            return Err("提醒启动参数不完整。".into());
        }
        return Ok(false);
    };
    let parsed = uuid::Uuid::parse_str(&uuid).map_err(|_| "提醒标识无效。".to_string())?;
    let uuid = parsed.to_string();
    let conn = rusqlite::Connection::open_with_flags(
        Path::new(&data_dir).join("chat.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .map_err(|e| format!("无法打开提醒数据库：{e}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(|e| e.to_string())?;
    let db = Db { conn, attachment_temp_root: Default::default() }; // Skip main-app recovery.
    match db.fire_reminder_if_due(&uuid)? {
        ReminderFire::Show(reminder) => {
            let bot = db.bot(&reminder.bot_id)?;
            show_dialog(&bot.name, &reminder.at, &reminder.message)?;
            unregister_os_task(&uuid)?;
        }
        ReminderFire::Inactive => {
            unregister_os_task(&uuid)?;
        }
        ReminderFire::NotDue => {}
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        context::ContextAssembler,
        models::{AvatarChange, BotInput},
    };
    use chrono::Timelike;

    fn setup() -> (Db, Bot, Conversation, PreparedContext) {
        let db = Db::memory().unwrap();
        let bot = db
            .save_bot(BotInput {
                memory_mode: None,
                id: None,
                name: "提醒测试人物".into(),
                persona: "测试人格".into(),
                avatar: AvatarChange::Keep,
            })
            .unwrap();
        let conversation = db.new_bot_conversation(&bot.id, None).unwrap();
        let prepared = ContextAssembler::assemble(
            db.context_input(
                &conversation.id,
                crate::claude::MODEL,
                "明天早上十点提醒我开会。",
            )
            .unwrap(),
            None,
        )
        .unwrap();
        (db, bot, conversation, prepared)
    }

    fn past() -> String {
        (Local::now() - chrono::Duration::minutes(1)).to_rfc3339()
    }
    fn future() -> String {
        (Local::now() + chrono::Duration::hours(2)).to_rfc3339()
    }
    fn fresh_prepared(db: &Db, conversation: &str) -> PreparedContext {
        ContextAssembler::assemble(
            db.context_input(conversation, crate::claude::MODEL, "再来一个提醒。")
                .unwrap(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn reminder_lifecycle_is_bot_scoped_cancel_is_atomic_and_privacy_voids_content() {
        let (db, bot, conversation, prepared) = setup();
        let reminder = db
            .create_reminder(&prepared, "提醒我开会", &future())
            .unwrap();
        assert_eq!(reminder.status, "creating");
        assert_eq!(reminder.bot_id, bot.id);
        assert_eq!(db.list_reminders(&bot.id).unwrap().len(), 1);

        let other = db
            .save_bot(BotInput {
                memory_mode: None,
                id: None,
                name: "另一个人物".into(),
                persona: "".into(),
                avatar: AvatarChange::Keep,
            })
            .unwrap();
        assert!(db.list_reminders(&other.id).unwrap().is_empty());
        assert!(db.get_reminder(&other.id, &reminder.id).is_err());
        assert!(db.cancel_reminder_row(&other.id, &reminder.id).is_err());

        let scheduled = db.set_reminder_scheduled(&reminder.id).unwrap();
        assert_eq!(scheduled.status, "scheduled");
        assert_eq!(scheduled.at, reminder.at);

        // Cancel only transitions from creating/scheduled; re-cancel is the
        // already-cancelled row, and fired rows cannot be cancelled.
        let cancelled = db.cancel_reminder_row(&bot.id, &reminder.id).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(
            db.cancel_reminder_row(&bot.id, &reminder.id)
                .unwrap()
                .status,
            "cancelled"
        );
        let reminder = db
            .create_reminder(&prepared, "再提醒一次", &past())
            .unwrap();
        db.set_reminder_scheduled(&reminder.id).unwrap();
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Show(_)
        ));
        assert_eq!(
            db.cancel_reminder_row(&bot.id, &reminder.id)
                .unwrap()
                .status,
            "fired"
        );

        // Privacy epoch change voids content; persona edits cancel creation.
        let reminder = db
            .create_reminder(&prepared, "隐私前提醒", &future())
            .unwrap();
        db.conn
            .execute(
                "UPDATE bot_memory_state SET privacy_epoch=privacy_epoch+1 WHERE bot_id=?",
                [&bot.id],
            )
            .unwrap();
        let stored = db.get_reminder(&bot.id, &reminder.id).unwrap();
        assert_eq!(stored.status, "cancelled");
        assert_eq!(stored.message, "");
        assert_eq!(stored.at, "");
        assert_eq!(stored.error, None);
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Inactive
        ));

        // Persona edits cancel creation (fresh context after privacy change).
        let prepared = fresh_prepared(&db, &conversation.id);
        let reminder = db
            .create_reminder(&prepared, "人格前提醒", &future())
            .unwrap();
        db.save_bot(BotInput {
            memory_mode: None,
            id: Some(bot.id.clone()),
            name: bot.name,
            persona: "新的人格".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
        assert_eq!(
            db.get_reminder(&bot.id, &reminder.id).unwrap().status,
            "cancelled"
        );

        // Bot deletion cascades reminder rows.
        db.delete_bot(&bot.id, 1).unwrap();
        assert!(db.list_reminders(&bot.id).unwrap().is_empty());
        assert!(db.get_reminder(&bot.id, &reminder.id).is_err());
    }

    #[test]
    fn fire_requires_scheduled_due_and_valid_scope_and_is_atomic() {
        let (db, bot, _conversation, prepared) = setup();

        // Scheduled and due fires once and marks the row atomically.
        let reminder = db.create_reminder(&prepared, "到点了", &past()).unwrap();
        db.set_reminder_scheduled(&reminder.id).unwrap();
        let fired = match db.fire_reminder_if_due(&reminder.id).unwrap() {
            ReminderFire::Show(reminder) => reminder,
            other => panic!("expected show, got {other:?}"),
        };
        assert_eq!(fired.status, "fired");
        assert_eq!(fired.message, "到点了");
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Inactive
        ));

        // A future time is not due; the row stays scheduled.
        let reminder = db.create_reminder(&prepared, "还没到", &future()).unwrap();
        db.set_reminder_scheduled(&reminder.id).unwrap();
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::NotDue
        ));
        assert_eq!(
            db.get_reminder(&bot.id, &reminder.id).unwrap().status,
            "scheduled"
        );

        // Cancelled and creating rows are inactive.
        let reminder = db.create_reminder(&prepared, "已取消", &past()).unwrap();
        db.cancel_reminder_row(&bot.id, &reminder.id).unwrap();
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Inactive
        ));
        let reminder = db.create_reminder(&prepared, "未注册", &past()).unwrap();
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Inactive
        ));

        // A stale privacy epoch while scheduled voids the reminder honestly.
        let reminder = db
            .create_reminder(&prepared, "过期上下文", &past())
            .unwrap();
        db.set_reminder_scheduled(&reminder.id).unwrap();
        db.conn
            .execute(
                "UPDATE reminders SET privacy_epoch=privacy_epoch+1 WHERE id=?",
                [&reminder.id],
            )
            .unwrap();
        assert!(matches!(
            db.fire_reminder_if_due(&reminder.id).unwrap(),
            ReminderFire::Inactive
        ));
        let stored = db.get_reminder(&bot.id, &reminder.id).unwrap();
        assert_eq!(stored.status, "cancelled");
        assert_eq!(stored.error.as_deref(), Some("提醒上下文已失效"));

        // Startup recovery closes interrupted creation.
        let reminder = db
            .create_reminder(&prepared, "中断创建", &future())
            .unwrap();
        db.recover_reminders().unwrap();
        assert_eq!(
            db.get_reminder(&bot.id, &reminder.id).unwrap().status,
            "failed"
        );
    }

    #[test]
    fn time_validation_and_scheduler_commands_hide_message_and_quote_paths() {
        assert!(validate_future_at("2026-11-02T10:00:00").is_err());
        assert!(validate_future_at("昨天").is_err());
        assert!(validate_future_at("2020-01-01T00:00:00+08:00").is_err());
        let at = future();
        assert_eq!(validate_future_at(&at).unwrap().to_rfc3339(), at);
        assert!(validate_message("  ").is_err());
        assert!(validate_message("提醒\n换行").is_err());
        assert_eq!(validate_message(" 开会 ").unwrap(), "开会");

        let command = register_command(
            Path::new("C:\\Program Files\\Hino\\hino.exe"),
            "3f2b1c4d-0000-0000-0000-000000000001",
            Path::new("D:\\My Data\\chat"),
            &validate_future_at(&at).unwrap().with_nanosecond(1).unwrap(),
        );
        assert!(command.contains(
            &(validate_future_at(&at).unwrap().with_nanosecond(0).unwrap()
                + chrono::Duration::seconds(1))
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
        ));
        assert!(command.contains("'C:\\Program Files\\Hino\\hino.exe'"));
        assert!(command.contains("--hino-reminder 3f2b1c4d-0000-0000-0000-000000000001"));
        assert!(command.contains("--reminder-data-dir \"D:\\My Data\\chat\""));
        assert!(command.contains("Hino-Reminder-3f2b1c4d-0000-0000-0000-000000000001"));
        assert!(command.contains("-StartWhenAvailable"));
        assert!(command.contains("-AllowStartIfOnBatteries"));
        assert!(command.contains("-LogonType Interactive"));
        assert!(!command.contains("开会"));
        assert!(!command.contains("ExecutionPolicy"));
        let unregister = unregister_command("3f2b1c4d-0000-0000-0000-000000000001");
        assert!(unregister.contains("Unregister-ScheduledTask"));
        assert!(unregister.contains("Hino-Reminder-3f2b1c4d-0000-0000-0000-000000000001"));

        assert!(!run_reminder_mode(&[]).unwrap());
        assert!(run_reminder_mode(&["--hino-reminder".to_string()]).is_err());
        assert!(run_reminder_mode(&["--hino-reminder".to_string(), "x".to_string()]).is_err());
        assert!(run_reminder_mode(&[
            "--hino-reminder".to_string(),
            "not-a-uuid".to_string(),
            "--reminder-data-dir".to_string(),
            "D:\\x".to_string()
        ])
        .is_err());
    }

    #[test]
    fn reminder_helper_does_not_interrupt_a_foreground_chat() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
        let conv = db.new_conversation(None).unwrap();
        let prepared = fresh_prepared(&db, &conv.id);
        let reminder = db
            .create_reminder(&prepared, "稍后提醒", &future())
            .unwrap();
        db.set_reminder_scheduled(&reminder.id).unwrap();
        db.conn.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('live',?,'live','assistant','','streaming','test','now')", [&conv.id]).unwrap();
        assert!(run_reminder_mode(&[
            "--hino-reminder".into(),
            reminder.id,
            "--reminder-data-dir".into(),
            dir.path().to_string_lossy().into_owned()
        ])
        .unwrap());
        let status: String = db
            .conn
            .query_row("SELECT status FROM messages WHERE id='live'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, "streaming");
    }
}
