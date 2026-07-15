//! 桌面目录选择与打开命令。

use std::path::PathBuf;
use tauri_plugin_dialog::DialogExt;

/// 展开用户主目录缩写，保持其他路径不变。
fn expand_tilde(path: &str) -> String {
    if path.starts_with('~') {
        if let Some(home) = dirs::home_dir() {
            if path == "~" {
                return home.to_string_lossy().to_string();
            }
            return path.replacen('~', &home.to_string_lossy(), 1);
        }
    }
    path.to_string()
}

/// 校验待打开路径存在、可访问且为目录。
fn validate_folder_path(path: &str) -> Result<PathBuf, String> {
    let expanded_path = PathBuf::from(expand_tilde(path));
    let metadata = std::fs::metadata(&expanded_path).map_err(|error| {
        let message = match error.kind() {
            std::io::ErrorKind::NotFound => "Directory does not exist",
            std::io::ErrorKind::PermissionDenied => "Directory is not accessible",
            _ => "Directory is unavailable",
        };
        format!("{message}: {} ({error})", expanded_path.display())
    })?;

    if !metadata.is_dir() {
        return Err(format!(
            "Selected path is not a directory: {}",
            expanded_path.display()
        ));
    }

    Ok(expanded_path)
}

#[tauri::command]
/// 打开系统目录选择器并返回选中的路径。
pub async fn select_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let folder_path = app.dialog().file().blocking_pick_folder();

    Ok(folder_path.map(|p| p.to_string()))
}

#[tauri::command]
/// 校验目录后调用系统打开器，并将失败原因返回前端。
pub async fn open_folder(path: String, app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let expanded_path = validate_folder_path(&path)?;
    let expanded_path_string = expanded_path.to_string_lossy().to_string();
    app.opener()
        .open_path(expanded_path_string, None::<&str>)
        .map_err(|error| {
            format!(
                "Failed to open directory {}: {error}",
                expanded_path.display()
            )
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! 桌面目录校验测试。

    use super::*;

    /// 验证不存在的目录会返回可见错误。
    #[test]
    fn validate_folder_path_rejects_missing_directory() {
        let missing =
            std::env::temp_dir().join(format!("skiller-missing-{}", uuid::Uuid::new_v4()));
        let error =
            validate_folder_path(&missing.to_string_lossy()).expect_err("reject missing directory");
        assert!(error.contains("does not exist"));
    }

    /// 验证普通文件不会被当作目录打开。
    #[test]
    fn validate_folder_path_rejects_regular_file() {
        let parent =
            std::env::temp_dir().join(format!("skiller-open-file-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&parent).expect("create test directory");
        let file_path = parent.join("file.txt");
        std::fs::write(&file_path, "file\n").expect("write test file");

        let error =
            validate_folder_path(&file_path.to_string_lossy()).expect_err("reject regular file");
        assert!(error.contains("not a directory"));

        std::fs::remove_dir_all(parent).expect("cleanup test directory");
    }
}
