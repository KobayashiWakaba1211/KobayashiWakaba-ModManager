//! Mod 启用/禁用：通过文件夹名加/去 DISABLED_ 前缀实现。

use std::fs;
use std::path::Path;

/// 启用/禁用某个 mod。
/// - mods_path: Mods 根目录
/// - character: 角色名
/// - mod_name: mod 名（干净名，不含 DISABLED_ 前缀）
/// - enabled: true=启用，false=禁用
pub fn set_mod_enabled(mods_path: &str, character: &str, mod_name: &str, enabled: bool) -> Result<(), String> {
    let char_dir = Path::new(mods_path).join(character);
    if !char_dir.is_dir() {
        return Err(format!("角色目录不存在: {character}"));
    }

    let clean = mod_name.trim();
    let current_folder = if enabled {
        // 要启用：当前可能是 DISABLED_xxx，也可能是 xxx
        let disabled = char_dir.join(format!("DISABLED_{clean}"));
        let normal = char_dir.join(clean);
        if disabled.is_dir() {
            disabled
        } else if normal.is_dir() {
            normal
        } else {
            return Err(format!("mod 目录不存在: {character}/{clean}"));
        }
    } else {
        // 要禁用：当前是 xxx
        let normal = char_dir.join(clean);
        if !normal.is_dir() {
            return Err(format!("mod 目录不存在: {character}/{clean}"));
        }
        normal
    };

    let target = if enabled {
        char_dir.join(clean)
    } else {
        char_dir.join(format!("DISABLED_{clean}"))
    };

    // 已是目标状态
    if current_folder == target {
        return Ok(());
    }

    // 目标已存在（同名冲突）
    if target.exists() {
        return Err(format!("目标目录已存在: {}", target.display()));
    }

    fs::rename(&current_folder, &target)
        .map_err(|e| format!("重命名失败: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggle_preserves_ini_and_existing_bridge_files() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mods = root.join("Mods");
        let mod_dir = mods.join("Character").join("Example");
        let cache = root.join("qaqm").join("cache");
        fs::create_dir_all(&mod_dir)?;
        fs::create_dir_all(&cache)?;
        let ini = b"[Constants]\r\nglobal persist $part = 1\r\n";
        let state = b"legacy cache";
        fs::write(mod_dir.join("mod.ini"), ini)?;
        fs::write(cache.join("qaqm_state_test.ini"), state)?;
        fs::write(root.join("d3dx_user.ini"), b"legacy loader")?;
        let mods_path = mods.to_string_lossy();
        set_mod_enabled(&mods_path, "Character", "Example", false)?;
        assert_eq!(fs::read(mods.join("Character/DISABLED_Example/mod.ini"))?, ini);
        set_mod_enabled(&mods_path, "Character", "Example", true)?;
        assert_eq!(fs::read(mod_dir.join("mod.ini"))?, ini);
        assert_eq!(fs::read(cache.join("qaqm_state_test.ini"))?, state);
        assert_eq!(fs::read(root.join("d3dx_user.ini"))?, b"legacy loader");
        assert!(!root.join("qaqm/qaqm_persist_active.ini").exists());
        Ok(())
    }
}
