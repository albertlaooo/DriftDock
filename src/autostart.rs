//! "Start with Windows", as a Task Scheduler task that runs at sign-in.
//!
//! The scheduled task is the source of truth, so it is never out of sync with
//! the config. (The HKCU\...\CurrentVersion\Run key isn't used because
//! Explorer doesn't always launch those entries.)

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const TASK: &str = "DriftDock";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The dock executable, which sits next to the settings executable.
pub fn dock_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.with_file_name("driftdock.exe"))
}

fn schtasks(args: &[&str]) -> Result<(), String> {
    let out = Command::new("schtasks.exe")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("couldn't run schtasks: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.trim().trim_start_matches("ERROR:").trim().to_string())
    }
}

fn task_exists(name: &str) -> bool {
    schtasks(&["/Query", "/TN", name]).is_ok()
}

pub fn is_enabled() -> bool {
    task_exists(TASK)
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if enabled {
        create_task()
    } else if task_exists(TASK) {
        schtasks(&["/Delete", "/TN", TASK, "/F"])
    } else {
        Ok(())
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn create_task() -> Result<(), String> {
    let exe = dock_exe().ok_or("could not find driftdock.exe")?;
    let dir = exe.parent().ok_or("could not find the program folder")?;
    // A logon trigger for just this user doesn't need administrator rights.
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(name)) => format!("{domain}\\{name}"),
        (_, Ok(name)) => name,
        _ => return Err("could not find the user name".into()),
    };
    let user = xml_escape(&user);
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts DriftDock when you sign in.</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#,
        exe = xml_escape(&exe.display().to_string()),
        dir = xml_escape(&dir.display().to_string()),
    );
    // schtasks wants the file as UTF-16 LE with a byte-order mark.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    let file = std::env::temp_dir().join(format!("driftdock-task-{}.xml", std::process::id()));
    std::fs::write(&file, bytes).map_err(|e| format!("couldn't write the task file: {e}"))?;
    let path = file.display().to_string();
    let result = schtasks(&["/Create", "/TN", TASK, "/XML", &path, "/F"]);
    let _ = std::fs::remove_file(&file);
    result
}
