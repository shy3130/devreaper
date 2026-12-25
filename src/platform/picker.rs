//! A native picker returns a local path without uploading files or exposing
//! a filesystem listing through the UI transport.
use crate::i18n::tr;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pick {
    Folder,
    File,
}

pub(crate) fn project_root(kind: Pick) -> Result<Option<String>, &'static str> {
    static DIALOG: Mutex<()> = Mutex::new(());
    let _guard = DIALOG.try_lock().map_err(|_| {
        tr(
            "已有选择窗口打开，请先完成选择。",
            "A picker is already open. Finish that selection first.",
        )
    })?;
    let prompt = match kind {
        Pick::Folder => tr(
            "DevReaper · 选择扫描文件夹或磁盘",
            "DevReaper · Choose a folder or drive",
        ),
        Pick::File => tr(
            "DevReaper · 选择文件以定位所在文件夹",
            "DevReaper · Locate a folder by choosing a file",
        ),
    };
    let unavailable = tr(
        "无法打开系统选择窗口，请手动输入完整路径。",
        "Could not open the system picker. Enter the full path instead.",
    );
    let output = dialog(kind, prompt).map_err(|_| unavailable)?;
    if !output.status.success() {
        // Both Zenity and KDialog exit with 1 when dismissed.
        #[cfg(not(any(target_os = "macos", windows)))]
        if output.status.code() == Some(1) && output.stderr.is_empty() {
            return Ok(None);
        }
        return Err(unavailable);
    }
    selected_directory(kind, &output.stdout)
}

fn selected_directory(kind: Pick, bytes: &[u8]) -> Result<Option<String>, &'static str> {
    let invalid = tr(
        "无法读取选择的路径，请重新选择或手动输入。",
        "Cannot read the selected path. Choose again or enter it manually.",
    );
    let raw = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let raw = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    if raw.is_empty() {
        return Ok(None);
    }
    let path = Path::new(raw);
    if !path.is_absolute() || raw.contains(['\r', '\n', '\0']) {
        return Err(invalid);
    }
    let folder = match kind {
        Pick::Folder => path,
        Pick::File if path.is_file() => path.parent().ok_or(invalid)?,
        Pick::File => return Err(invalid),
    };
    // AppleScript appends a slash for directories. Keep the separator on a drive root.
    let folder = folder.components().as_path();
    let value = folder.to_str().ok_or(invalid)?;
    if !folder.is_dir() || value.trim() != value {
        return Err(invalid);
    }
    Ok(Some(value.to_owned()))
}

#[cfg(target_os = "macos")]
fn dialog(kind: Pick, prompt: &str) -> std::io::Result<Output> {
    const SCRIPT: &str = r#"on run argv
        activate
        try
            if item 1 of argv is "folder" then
                set selectionPath to choose folder with prompt (item 2 of argv)
            else
                set selectionPath to choose file with prompt (item 2 of argv)
            end if
            return POSIX path of selectionPath
        on error number -128
            return ""
        end try
    end run"#;
    let mode = if kind == Pick::Folder {
        "folder"
    } else {
        "file"
    };
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.args(["-e", SCRIPT, mode, prompt]);
    run_dialog(&mut cmd)
}

#[cfg(windows)]
fn dialog(kind: Pick, prompt: &str) -> std::io::Result<Output> {
    const SCRIPT: &str = r#"
        $ErrorActionPreference = 'Stop'
        Add-Type -AssemblyName System.Windows.Forms
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
        if ($env:DEVREAPER_PICK_FOLDER -eq '1') {
            $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
            $dialog.Description = $env:DEVREAPER_PICK_TITLE
            $dialog.ShowNewFolderButton = $false
        } else {
            $dialog = New-Object System.Windows.Forms.OpenFileDialog
            $dialog.Title = $env:DEVREAPER_PICK_TITLE
        }
        if ($dialog.ShowDialog() -eq 'OK') {
            if ($env:DEVREAPER_PICK_FOLDER -eq '1') { [Console]::Write($dialog.SelectedPath) }
            else { [Console]::Write($dialog.FileName) }
        }
        $dialog.Dispose()
    "#;
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-STA", "-Command", SCRIPT])
        .env("DEVREAPER_PICK_TITLE", prompt)
        .env(
            "DEVREAPER_PICK_FOLDER",
            if kind == Pick::Folder { "1" } else { "0" },
        );
    run_dialog(&mut cmd)
}

fn run_dialog(cmd: &mut Command) -> std::io::Result<Output> {
    crate::platform::exec::run_bounded(cmd, std::time::Duration::from_secs(120))
        .ok_or_else(|| std::io::Error::other("file picker timed out or failed to start"))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn dialog(kind: Pick, prompt: &str) -> std::io::Result<Output> {
    let mut zenity = Command::new("zenity");
    zenity.args(["--file-selection", "--title", prompt]);
    if kind == Pick::Folder {
        zenity.arg("--directory");
    }
    match run_dialog(&mut zenity) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mode = if kind == Pick::Folder {
                "--getexistingdirectory"
            } else {
                "--getopenfilename"
            };
            let mut kdialog = Command::new("kdialog");
            kdialog.args(["--title", prompt, mode]);
            run_dialog(&mut kdialog)
        }
        output => output,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissing_a_picker_does_not_select_a_path() {
        assert_eq!(selected_directory(Pick::Folder, b"\n"), Ok(None));
        assert_eq!(selected_directory(Pick::File, b""), Ok(None));
        for raw in [b"relative".as_slice(), b"/one\n/two\n", b"\xff"] {
            assert!(selected_directory(Pick::Folder, raw).is_err());
        }
    }

    #[test]
    fn folder_and_file_pickers_resolve_the_same_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("code & 文档");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("Cargo.toml");
        std::fs::write(&file, "").unwrap();
        let folder_output = format!("{}/\n", folder.display());
        let file_output = format!("{}\r\n", file.display());
        let expected = Some(folder.to_str().unwrap().to_owned());
        assert_eq!(
            selected_directory(Pick::Folder, folder_output.as_bytes()),
            Ok(expected.clone())
        );
        assert_eq!(
            selected_directory(Pick::File, file_output.as_bytes()),
            Ok(expected)
        );
        assert!(selected_directory(Pick::File, folder_output.as_bytes()).is_err());
        assert!(selected_directory(Pick::Folder, file_output.as_bytes()).is_err());
    }
}
