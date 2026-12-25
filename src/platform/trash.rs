use std::fs;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub fn move_to_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| format!("移入废纸篓失败: {e}"))
}

pub fn remove_permanent(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("读取路径元数据失败: {e}"))?;
    if meta.file_type().is_symlink() || meta.file_type().is_file() {
        if let Err(e) = fs::remove_file(path) {
            if e.kind() == ErrorKind::PermissionDenied && meta.file_type().is_file() {
                make_entry_writable(path, &meta);
                return fs::remove_file(path).map_err(|e2| format!("删除文件失败: {e2}"));
            }
            return Err(format!("删除文件失败: {e}"));
        }
        Ok(())
    } else if meta.file_type().is_dir() {
        #[cfg(unix)]
        ensure_no_nested_mounts(path, std::os::unix::fs::MetadataExt::dev(&meta))?;
        match fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                // 兼容 Go mod cache / Windows 只读属性目录（绝不跟随符号链接）
                make_tree_writable(path);
                fs::remove_dir_all(path).map_err(|e2| format!("删除目录失败: {e2}"))
            }
            Err(e) => Err(format!("删除目录失败: {e}")),
        }
    } else {
        Err("拒绝删除非普通文件/目录（如 Socket 或管道）".to_string())
    }
}

#[cfg(unix)]
fn ensure_no_nested_mounts(root: &Path, root_dev: u64) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            // symlink_metadata 绝不跟随软链接，挂载点检查也只看本卷内子目录
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.dev() != root_dev {
                return Err(format!(
                    "目录内包含跨设备嵌套挂载点，拒绝删除: {}",
                    entry.path().display()
                ));
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Ok(())
}

fn make_entry_writable(path: &Path, meta: &fs::Metadata) {
    let mut perms = meta.permissions();
    #[cfg(unix)]
    {
        let target_mode = if meta.file_type().is_dir() {
            perms.mode() | 0o700
        } else {
            perms.mode() | 0o600
        };
        if perms.mode() != target_mode {
            perms.set_mode(target_mode);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn make_tree_writable(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(meta) = fs::symlink_metadata(&dir) {
            if meta.file_type().is_symlink() {
                continue;
            }
            make_entry_writable(&dir, &meta);
            if meta.file_type().is_dir()
                && let Ok(rd) = fs::read_dir(&dir)
            {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if let Ok(ft) = entry.file_type()
                        && !ft.is_symlink()
                    {
                        stack.push(p);
                    }
                }
            }
        }
    }
}
