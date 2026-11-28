#![windows_subsystem = "windows"]
fn main() {
    // The scheduled reminder task launches this binary with
    // --hino-reminder <UUID> --reminder-data-dir <DB directory>; handle it
    // before the Tauri single-instance plugin or window setup so a running
    // chat app is never reopened.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match hino_chat_core::reminders::run_reminder_mode(&args) {
        Ok(true) => {}
        Ok(false) => hino_chat_core::run(),
        Err(error) => {
            eprintln!("Hino 提醒执行失败：{error}");
            std::process::exit(1);
        }
    }
}
