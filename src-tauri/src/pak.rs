//! 独立的 PAK 文件管理，不负责游戏加载或签名处理。
use serde::Serialize;
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Component, Path, PathBuf}};

#[derive(Serialize)]
pub struct PakEntry { pub character: String, pub name: String, pub enabled: bool, pub groups: usize, pub error: Option<String>, pub warning: Option<String>, pub conflict: bool, pub modified: u64, pub cover: String }

static PAK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 从 PAK 资源中的可读线索推测的切换按键。
#[derive(Clone, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct PakHotkey {
    pub description: String,
    pub key: String,
}

fn recognized_key(value: &str) -> Option<String> {
    let key = value.trim();
    let display = match key.to_ascii_lowercase().as_str() {
        "left" => "←", "right" => "→", "up" => "↑", "down" => "↓",
        "slash" => "/", "spacebar" | "space" => "Space",
        "pageup" => "PageUp", "pagedown" => "PageDown", "home" => "Home",
        "end" => "End", "insert" => "Insert", "delete" => "Delete",
        other if other.len() == 1 && other.as_bytes()[0].is_ascii_alphanumeric() => return Some(key.to_ascii_uppercase()),
        other if other.starts_with('f') && other[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => return Some(key.to_ascii_uppercase()),
        _ => return None,
    };
    Some(display.to_string())
}

fn sniff_hotkey_text(text: &str, found: &mut BTreeSet<PakHotkey>) {
    for (field, description) in [("NextHotkey", "下一项"), ("PreviousHotkey", "上一项")] {
        let marker = format!("\"{field}\"");
        for (index, _) in text.match_indices(&marker) {
            let Some(value) = text.get(index + marker.len()..).and_then(|s| s.trim_start().strip_prefix(':')).map(str::trim_start) else { continue };
            let Some(value) = value.strip_prefix('"').and_then(|s| s.split('"').next()) else { continue };
            if let Some(key) = recognized_key(value) {
                found.insert(PakHotkey { description: description.into(), key });
            }
        }
    }
    if text.to_ascii_lowercase().contains("slash opens / closes this menu") {
        found.insert(PakHotkey { description: "打开 / 关闭切换面板".into(), key: "/".into() });
    }
    // UE cooked name tables concatenate names. Require the controller and input function
    // in the same bounded window, plus known name-table boundaries for each key.
    const CONTROLLER: &str = "ExecuteUbergraph_BP_NTE_MeshToggleActor";
    const INPUT: &str = "CallFunc_WasInputKeyJustPressed_ReturnValue";
    for (position, _) in text.match_indices(CONTROLLER) {
        let mut start = position.saturating_sub(8192);
        let mut end = (position + CONTROLLER.len() + 8192).min(text.len());
        while !text.is_char_boundary(start) { start += 1; }
        while !text.is_char_boundary(end) { end -= 1; }
        let Some(window) = text.get(start..end) else { continue };
        if !window.contains(INPUT) || !window.contains("WidgetRef") { continue; }
        for (marker, key) in [
            ("NotifyAnimBPActiveNumPadZeroObjectProperty", "Num 0"),
            ("WidgetRefZeroBP_NTE_MeshToggleActor", "0"),
            ("UberGraphFrameUpUpdateButtonColorByIndex", "↑"),
        ] {
            if window.contains(marker) {
                found.insert(PakHotkey { description: "可能的面板按键".into(), key: key.into() });
            }
        }
    }
}

fn sniff_ucas(path: &Path, found: &mut BTreeSet<PakHotkey>) -> std::io::Result<()> {
    use std::io::Read;
    const CHUNK: usize = 1024 * 1024;
    const OVERLAP: usize = 4096;
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0u8; CHUNK + OVERLAP];
    let mut carry = 0;
    loop {
        let count = file.read(&mut buffer[carry..])?;
        if count == 0 { break; }
        let size = carry + count;
        sniff_hotkey_text(&String::from_utf8_lossy(&buffer[..size]), found);
        for offset in 0..2 {
            let text: String = buffer[offset..size].chunks_exact(2).map(|pair| {
                let code = u16::from_le_bytes([pair[0], pair[1]]);
                if (32..=126).contains(&code) { char::from_u32(u32::from(code)).unwrap_or(' ') } else { ' ' }
            }).collect();
            sniff_hotkey_text(&text, found);
        }
        carry = size.min(OVERLAP);
        buffer.copy_within(size - carry..size, 0);
    }
    Ok(())
}

fn collect_pak_hotkeys(dir: &Path, found: &mut BTreeSet<PakHotkey>, depth: usize) {
    if depth > 16 { return; }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        if is_link(&meta) { continue; }
        if meta.is_dir() { collect_pak_hotkeys(&entry.path(), found, depth + 1); }
        else if meta.is_file() && entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("ucas")) {
            if let Err(error) = sniff_ucas(&entry.path(), found) { eprintln!("PAK hotkey scan failed: {error}"); }
        }
    }
}

/// 只读嗅探所选异环 Mod 的 UCAS 切换按键；无法识别的资源返回空列表。
#[tauri::command]
pub async fn pak_get_hotkeys(repo: String, character: String, name: String) -> Result<Vec<PakHotkey>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = repo_only(&repo)?;
        let dir = safe_child(&r, &character, &name)?;
        let meta = fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
        if is_link(&meta) || !meta.is_dir() { return Err("Mod 目录无效或包含链接".into()); }
        let mut found = BTreeSet::new();
        collect_pak_hotkeys(&dir, &mut found, 0);
        Ok(found.into_iter().collect())
    }).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod pak_hotkey_tests {
    use super::*;
    #[test]
    fn identifies_known_text_and_ignores_unknown_keys() {
        let mut found = BTreeSet::new();
        sniff_hotkey_text(r#"{"NextHotkey":"Right","PreviousHotkey":"Left"} Slash opens / closes this menu"#, &mut found);
        assert!(found.contains(&PakHotkey { description: "下一项".into(), key: "→".into() }));
        assert!(found.contains(&PakHotkey { description: "上一项".into(), key: "←".into() }));
        assert!(found.contains(&PakHotkey { description: "打开 / 关闭切换面板".into(), key: "/".into() }));
        let before = found.len();
        sniff_hotkey_text(r#"{"NextHotkey":"not_a_key"}"#, &mut found);
        assert_eq!(found.len(), before);
    }
    #[test]
    fn detects_mesh_toggle_candidates_only_with_controller_context() {
        let mut found = BTreeSet::new();
        sniff_hotkey_text("NotifyAnimBPActiveNumPadZeroObjectProperty UberGraphFrameUpUpdateButtonColorByIndex WidgetRefZeroBP_NTE_MeshToggleActor", &mut found);
        assert!(found.is_empty());
        let text = "CallFunc_WasInputKeyJustPressed_ReturnValue ExecuteUbergraph_BP_NTE_MeshToggleActor NotifyAnimBPActiveNumPadZeroObjectProperty UberGraphFrameUpUpdateButtonColorByIndex WidgetRefZeroBP_NTE_MeshToggleActor";
        sniff_hotkey_text(text, &mut found);
        for key in ["0", "Num 0", "↑"] {
            assert!(found.contains(&PakHotkey { description: "可能的面板按键".into(), key: key.into() }));
        }
    }
    #[test]
    fn scans_real_mesh_toggle_sample_when_provided() {
        if let Some(path) = std::env::var_os("PAK_HOTKEY_SAMPLE_MESH") {
            let mut found = BTreeSet::new();
            collect_pak_hotkeys(Path::new(&path), &mut found, 0);
            for key in ["0", "Num 0", "↑"] {
                assert!(found.contains(&PakHotkey { description: "可能的面板按键".into(), key: key.into() }), "{found:?}");
            }
        }
    }
    #[test]
    fn scans_real_samples_when_provided() {
        for (variable, expected) in [("PAK_HOTKEY_SAMPLE_MENU", "/"), ("PAK_HOTKEY_SAMPLE_CYCLE", "→")] {
            if let Some(path) = std::env::var_os(variable) {
                let mut found = BTreeSet::new();
                collect_pak_hotkeys(Path::new(&path), &mut found, 0);
                assert!(found.iter().any(|entry| entry.key == expected), "{variable}: {found:?}");
                if variable == "PAK_HOTKEY_SAMPLE_CYCLE" { assert!(found.iter().any(|entry| entry.key == "←")); }
            }
        }
    }
    #[test]
    fn reads_utf16_across_chunk_boundaries() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.ucas");
        let mut data = vec![0u8; 1024 * 1024 - 20];
        for unit in r#"{"NextHotkey":"Right","PreviousHotkey":"Left"}"#.encode_utf16() { data.extend(unit.to_le_bytes()); }
        fs::write(&path, data)?;
        let mut found = BTreeSet::new();
        sniff_ucas(&path, &mut found)?;
        assert_eq!(found.len(), 2);
        Ok(())
    }
}

/// 根据所选 Launcher 向上查找游戏目录，并验证游戏 Paks 结构。
#[tauri::command]
pub fn pak_root_from_launcher(launcher: String) -> Result<String, String> {
    let selected = Path::new(&launcher);
    let filename = selected.file_name().and_then(|n| n.to_str()).ok_or("无法识别启动器文件名")?;
    let lower = filename.to_ascii_lowercase();
    if !lower.contains("launcher") || !lower.ends_with(".exe") {
        return Err("请选择名称包含 Launcher 的 exe 文件".into());
    }
    if !selected.is_file() { return Err("启动器文件不存在或无法访问".into()); }
    let parent = selected.parent().ok_or("无法识别启动器所在文件夹")?;
    let root = parent.ancestors().find(|dir| {
        dir.file_name().and_then(|n| n.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("Neverness To Everness"))
    }).ok_or("未在启动器的上级目录中找到 Neverness To Everness 文件夹，请确认选择的是异环游戏启动器")?;
    pak_active_path(root.to_string_lossy().into_owned())?;
    Ok(root.to_string_lossy().into_owned())
}

/// 验证异环根目录并推算 PAK 生效目录；不创建任何文件夹。
#[tauri::command]
pub fn pak_active_path(game_root: String) -> Result<String, String> {
    let root = fs::canonicalize(&game_root).map_err(|e| format!("无法访问游戏根目录: {e}"))?;
    if !root.is_dir() { return Err("请选择游戏根文件夹".into()); }
    let paks = root.join("Client").join("WindowsNoEditor").join("HT").join("Content").join("Paks");
    if !paks.is_dir() { return Err(format!("游戏根目录中未找到 Paks 目录: {}", paks.display())); }
    Ok(paks.join("MOD").to_string_lossy().into_owned())
}

fn is_link(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() { return true; }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 { return true; }
    }
    false
}

fn segment(value: &str) -> Result<&str, String> {
    let mut parts = Path::new(value).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(part)), None) if !value.trim().is_empty() && !value.ends_with([' ', '.']) && part.to_string_lossy() == value && !value.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) => Ok(value),
        _ => Err("名称必须是单个合法目录名".into()),
    }
}

fn repo_only(repo: &str) -> Result<PathBuf, String> {
    let trimmed = repo.trim();
    if trimmed.is_empty() { return Err("尚未配置 Mod 仓库目录".into()); }
    let r = fs::canonicalize(trimmed).map_err(|e| format!("无法访问 Mod 仓库目录: {e}"))?;
    let meta = fs::symlink_metadata(&r).map_err(|e| format!("读取 Mod 仓库目录失败: {e}"))?;
    if !meta.is_dir() || is_link(&meta) { return Err("Mod 仓库目录必须是普通文件夹".into()); }
    Ok(r)
}

/// 校验并规范化用户选择的普通文件夹路径（用于 PAK 游戏的仓库 / 生效目录），返回去掉 `\\?\` 前缀的路径。
pub fn validate_plain_dir(input: &str, label: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() { return Err(format!("尚未选择{label}")); }
    let path = fs::canonicalize(trimmed).map_err(|e| format!("无法访问{label}: {e}"))?;
    let meta = fs::symlink_metadata(&path).map_err(|e| format!("读取{label}失败: {e}"))?;
    if !meta.is_dir() || is_link(&meta) { return Err(format!("{label}必须是普通文件夹")); }
    let text = path.to_string_lossy();
    let clean = text
        .strip_prefix(r"\\?\")
        .filter(|rest| !rest.to_ascii_uppercase().starts_with(r"UNC\"))
        .unwrap_or(&text);
    Ok(clean.to_string())
}

/// 确保 Mod 仓库与游戏生效目录互不包含（两者都必须已存在）。
pub fn ensure_disjoint(repo: &str, active: &str) -> Result<(), String> {
    let r = fs::canonicalize(repo).map_err(|e| format!("无法访问 Mod 仓库目录: {e}"))?;
    let a = fs::canonicalize(active).map_err(|e| format!("无法访问 Mod 生效目录: {e}"))?;
    if a.starts_with(&r) || r.starts_with(&a) {
        return Err("Mod 仓库目录和游戏生效目录必须是互不包含的目录".into());
    }
    Ok(())
}

fn roots(repo: &str, active: &str) -> Result<(PathBuf, PathBuf), String> {
    let r = repo_only(repo)?;
    let active_trimmed = active.trim();
    if active_trimmed.is_empty() { return Err("尚未配置游戏生效目录".into()); }
    let a = match fs::canonicalize(active_trimmed) {
        Ok(path) => {
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("读取生效目录失败: {e}"))?;
            if !meta.is_dir() || is_link(&meta) { return Err("游戏生效目录必须是普通文件夹".into()); }
            path
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let p = Path::new(active_trimmed);
            let parent = p.parent().ok_or("无效的游戏生效目录")?;
            let folder = p.file_name().ok_or("无效的游戏生效目录")?;
            let canon_parent = fs::canonicalize(parent).map_err(|err| format!("无法访问 Paks 目录: {err}"))?;
            if !canon_parent.is_dir() { return Err("游戏 Paks 目录不存在".into()); }
            canon_parent.join(folder)
        }
        Err(e) => return Err(format!("无法访问生效目录: {e}")),
    };
    if a.starts_with(&r) || r.starts_with(&a) { return Err("Mod 仓库目录和游戏生效目录必须是互不包含的目录".into()); }
    Ok((r, a))
}

#[derive(Debug)]
pub(crate) enum ActiveSlot {
    Absent,
    JunctionToRepo { canonical_target: PathBuf },
    DanglingJunctionToRepo,
    ForeignLink(String),
    RealDir,
    OtherFile,
}

#[cfg(windows)]
pub(crate) mod junction {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_NOT_A_REPARSE_POINT, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetVolumeInformationW, GetVolumePathNameW, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{FSCTL_GET_REPARSE_POINT, FSCTL_SET_REPARSE_POINT};
    const MAXIMUM_REPARSE_DATA_BUFFER_SIZE: usize = 16 * 1024;

    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const FILE_SUPPORTS_REPARSE_POINTS: u32 = 0x0000_0080;

    fn encode_utf16_nul(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if !rest.to_ascii_uppercase().starts_with(r"UNC\") {
                return PathBuf::from(rest);
            }
        }
        path.to_path_buf()
    }

    fn has_parent_dir(path: &Path) -> bool {
        path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    }

    fn windows_path_starts_with_strict(child: &Path, parent: &Path) -> bool {
        if has_parent_dir(child) || has_parent_dir(parent) {
            return false;
        }
        let child_parts: Vec<String> = child.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        let parent_parts: Vec<String> = parent.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        child_parts.len() > parent_parts.len() && child_parts.starts_with(&parent_parts)
    }

    /// 检查目录所在卷是否支持 NTFS/ReFS 重解析点（目录联接）。
    pub(crate) fn ensure_ntfs_volume(path: &Path) -> Result<(), String> {
        let existing = path.ancestors().find(|p| p.exists()).ok_or("无法定位目标磁盘路径")?;
        let wide = encode_utf16_nul(existing);
        let mut vol_buf = vec![0u16; 512];
        let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), vol_buf.as_mut_ptr(), vol_buf.len() as u32) };
        if ok == 0 {
            return Err(format!("无法识别所在磁盘卷: {}", std::io::Error::last_os_error()));
        }
        let mut flags: u32 = 0;
        let mut fs_buf = vec![0u16; 64];
        let info_ok = unsafe {
            GetVolumeInformationW(
                vol_buf.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut flags,
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            )
        };
        if info_ok == 0 {
            return Err(format!("无法读取磁盘文件系统信息: {}", std::io::Error::last_os_error()));
        }
        let fs_len = fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len());
        let fs_name = String::from_utf16_lossy(&fs_buf[..fs_len]);
        if (flags & FILE_SUPPORTS_REPARSE_POINTS) == 0 {
            return Err(format!("游戏目录所在磁盘格式为 {fs_name}，不支持 NTFS 目录联接 (Junction)"));
        }
        Ok(())
    }

    fn normalize_target_for_junction(target_dir: &Path) -> Result<String, String> {
        let canon = fs::canonicalize(target_dir).map_err(|e| format!("无法规范化目标目录: {e}"))?;
        let text = canon.to_str().ok_or("目标路径包含不受支持的字符")?;
        if text.to_ascii_uppercase().starts_with(r"\\?\UNC\") || (text.starts_with(r"\\") && !text.starts_with(r"\\?\")) {
            return Err("网络共享 (UNC) 路径不支持作为 NTFS 目录联接目标".into());
        }
        Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_string())
    }

    /// 创建无需管理员权限的 NTFS 目录联接 (`link_path` -> `target_dir`)。
    pub(crate) fn create_junction(link_path: &Path, target_dir: &Path) -> Result<(), String> {
        let target_meta = fs::symlink_metadata(target_dir).map_err(|e| format!("读取仓库 Mod 目录失败: {e}"))?;
        if !target_meta.is_dir() || is_link(&target_meta) {
            return Err("仓库 Mod 目录无效或包含重解析点".into());
        }
        ensure_ntfs_volume(link_path)?;
        match fs::symlink_metadata(link_path) {
            Ok(_) => return Err("生效目录位置已存在同名项，未创建联接".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("检查生效目录失败: {e}")),
        }

        let clean_target = normalize_target_for_junction(target_dir)?;
        let substitute = format!(r"\??\{clean_target}");
        let sub_u16: Vec<u16> = substitute.encode_utf16().collect();
        let print_u16: Vec<u16> = clean_target.encode_utf16().collect();
        let sub_bytes = sub_u16.len().checked_mul(2).and_then(|n| u16::try_from(n).ok()).ok_or("目标路径过长")?;
        let print_bytes = print_u16.len().checked_mul(2).and_then(|n| u16::try_from(n).ok()).ok_or("目标路径过长")?;
        let reparse_data_len = 8usize + sub_bytes as usize + 2 + print_bytes as usize + 2;
        let total_len = 8usize + reparse_data_len;
        if total_len > MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize {
            return Err("目标路径过长，超出 NTFS 目录联接缓冲区上限".into());
        }

        let mut raw = vec![0u32; total_len.div_ceil(4)];
        let buf = unsafe { std::slice::from_raw_parts_mut(raw.as_mut_ptr().cast::<u8>(), total_len) };
        buf[0..4].copy_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        buf[4..6].copy_from_slice(&(reparse_data_len as u16).to_le_bytes());
        buf[6..8].copy_from_slice(&0u16.to_le_bytes());
        buf[8..10].copy_from_slice(&0u16.to_le_bytes());
        buf[10..12].copy_from_slice(&sub_bytes.to_le_bytes());
        buf[12..14].copy_from_slice(&(sub_bytes + 2).to_le_bytes());
        buf[14..16].copy_from_slice(&print_bytes.to_le_bytes());
        let mut cursor = 16usize;
        for ch in sub_u16 {
            buf[cursor..cursor + 2].copy_from_slice(&ch.to_le_bytes());
            cursor += 2;
        }
        buf[cursor..cursor + 2].copy_from_slice(&0u16.to_le_bytes());
        cursor += 2;
        for ch in print_u16 {
            buf[cursor..cursor + 2].copy_from_slice(&ch.to_le_bytes());
            cursor += 2;
        }
        buf[cursor..cursor + 2].copy_from_slice(&0u16.to_le_bytes());

        if let Some(parent) = link_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建联接父目录失败: {e}"))?;
        }
        fs::create_dir(link_path).map_err(|e| format!("创建联接占位目录失败: {e}"))?;

        let wide = encode_utf16_nul(link_path);
        let result = unsafe {
            let handle: HANDLE = CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                Err(format!("打开联接句柄失败: {}", std::io::Error::last_os_error()))
            } else {
                let mut returned: u32 = 0;
                let ok = DeviceIoControl(
                    handle,
                    FSCTL_SET_REPARSE_POINT,
                    raw.as_ptr().cast(),
                    total_len as u32,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                );
                let err = if ok == 0 {
                    Some(format!("设置 NTFS 目录联接失败: {}", std::io::Error::last_os_error()))
                } else {
                    None
                };
                CloseHandle(handle);
                match err { Some(msg) => Err(msg), None => Ok(()) }
            }
        };
        if result.is_err() {
            let _ = fs::remove_dir(link_path);
        }
        result
    }

    fn read_reparse_point(link_path: &Path) -> Result<Option<(u32, String)>, String> {
        let wide = encode_utf16_nul(link_path);
        let mut raw = vec![0u32; (MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize).div_ceil(4)];
        let mut returned: u32 = 0;
        let ok = unsafe {
            let handle: HANDLE = CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                return Err(format!("读取重解析点句柄失败: {}", std::io::Error::last_os_error()));
            }
            let ok = DeviceIoControl(
                handle,
                FSCTL_GET_REPARSE_POINT,
                std::ptr::null(),
                0,
                raw.as_mut_ptr().cast(),
                (raw.len() * 4) as u32,
                &mut returned,
                std::ptr::null_mut(),
            );
            let os_err = std::io::Error::last_os_error();
            CloseHandle(handle);
            if ok == 0 {
                if os_err.raw_os_error() == Some(ERROR_NOT_A_REPARSE_POINT as i32) {
                    return Ok(None);
                }
                return Err(format!("读取 NTFS 重解析点失败: {os_err}"));
            }
            ok
        };
        let _ = ok;
        let len = returned as usize;
        if len < 16 {
            return Err("重解析点数据不完整".into());
        }
        let buf = unsafe { std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), len) };
        let tag = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        if tag != IO_REPARSE_TAG_MOUNT_POINT {
            return Ok(Some((tag, String::new())));
        }
        let sub_off = u16::from_le_bytes([buf[8], buf[9]]) as usize;
        let sub_len = u16::from_le_bytes([buf[10], buf[11]]) as usize;
        let print_off = u16::from_le_bytes([buf[12], buf[13]]) as usize;
        let print_len = u16::from_le_bytes([buf[14], buf[15]]) as usize;
        let path_area = &buf[16..len];
        let (off, byte_len) = if sub_len > 0 { (sub_off, sub_len) } else { (print_off, print_len) };
        if byte_len % 2 != 0 || off.checked_add(byte_len).is_none_or(|end| end > path_area.len()) {
            return Err("重解析点路径偏移越界".into());
        }
        let units: Vec<u16> = path_area[off..off + byte_len]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let raw_str = String::from_utf16_lossy(&units);
        let stripped = raw_str.strip_prefix(r"\??\").unwrap_or(&raw_str);
        Ok(Some((tag, stripped.to_string())))
    }

    /// 读取目录联接的原始目标路径（已去掉 `\??\` 前缀）；不是挂载点联接时返回 None。
    pub(crate) fn read_junction_target(link_path: &Path) -> Result<Option<String>, String> {
        match read_reparse_point(link_path)? {
            Some((tag, target)) if tag == IO_REPARSE_TAG_MOUNT_POINT && !target.is_empty() => Ok(Some(target)),
            _ => Ok(None),
        }
    }

    pub(crate) fn inspect_active_slot(slot_path: &Path, repo_root: &Path) -> Result<ActiveSlot, String> {
        let meta = match fs::symlink_metadata(slot_path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ActiveSlot::Absent),
            Err(e) => return Err(format!("检查生效目录槽位失败: {e}")),
        };
        if !is_link(&meta) {
            return Ok(if meta.is_dir() { ActiveSlot::RealDir } else { ActiveSlot::OtherFile });
        }
        let Some((tag, target_str)) = read_reparse_point(slot_path)? else {
            return Ok(ActiveSlot::ForeignLink("无效的重解析点".into()));
        };
        if tag != IO_REPARSE_TAG_MOUNT_POINT {
            return Ok(ActiveSlot::ForeignLink(format!("重解析点类型不受支持 (0x{tag:08X})")));
        }
        if target_str.is_empty() || target_str.to_ascii_uppercase().starts_with(r"UNC\") {
            return Ok(ActiveSlot::ForeignLink("不支持的联接目标".into()));
        }
        let target_path = Path::new(&target_str);
        if has_parent_dir(target_path) {
            return Ok(ActiveSlot::ForeignLink("联接目标包含相对父路径".into()));
        }
        match fs::canonicalize(target_path) {
            Ok(canon_target) => {
                if canon_target.starts_with(repo_root) && canon_target != repo_root {
                    Ok(ActiveSlot::JunctionToRepo { canonical_target: canon_target })
                } else {
                    Ok(ActiveSlot::ForeignLink(format!("指向仓库外目录: {target_str}")))
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let clean_repo = strip_verbatim_prefix(repo_root);
                if windows_path_starts_with_strict(target_path, &clean_repo) {
                    Ok(ActiveSlot::DanglingJunctionToRepo)
                } else {
                    Ok(ActiveSlot::ForeignLink(format!("悬空联接指向仓库外目录: {target_str}")))
                }
            }
            Err(e) => Ok(ActiveSlot::ForeignLink(format!("无法访问联接目标: {e}"))),
        }
    }

    pub(crate) fn remove_junction(link_path: &Path, repo_root: &Path) -> Result<(), String> {
        match inspect_active_slot(link_path, repo_root)? {
            ActiveSlot::Absent => Ok(()),
            ActiveSlot::JunctionToRepo { .. } | ActiveSlot::DanglingJunctionToRepo => {
                fs::remove_dir(link_path).map_err(|e| format!("移除目录联接失败: {e}"))
            }
            ActiveSlot::RealDir => Err("目标位置是实体文件夹而非目录联接，已中止操作".into()),
            ActiveSlot::OtherFile => Err("目标位置是普通文件而非目录联接，已中止操作".into()),
            ActiveSlot::ForeignLink(reason) => Err(format!("检测到非本管理器创建的链接（{reason}），已中止移除")),
        }
    }
}

#[cfg(not(windows))]
pub(crate) mod junction {
    use super::*;
    pub(crate) fn ensure_ntfs_volume(_path: &Path) -> Result<(), String> { Err("仅 Windows 支持 NTFS 目录联接".into()) }
    pub(crate) fn create_junction(_link_path: &Path, _target_dir: &Path) -> Result<(), String> { Err("仅 Windows 支持 NTFS 目录联接".into()) }
    pub(crate) fn read_junction_target(_link_path: &Path) -> Result<Option<String>, String> { Ok(None) }
    pub(crate) fn inspect_active_slot(_slot_path: &Path, _repo_root: &Path) -> Result<ActiveSlot, String> { Err("仅 Windows 支持 NTFS 目录联接".into()) }
    pub(crate) fn remove_junction(_link_path: &Path, _repo_root: &Path) -> Result<(), String> { Err("仅 Windows 支持 NTFS 目录联接".into()) }
}

fn cleanup_empty_active_char_dir(active_root: &Path, character: &str) {
    let char_dir = active_root.join(character);
    if let Ok(meta) = fs::symlink_metadata(&char_dir) {
        if meta.is_dir() && !is_link(&meta) {
            let _ = fs::remove_dir(&char_dir);
        }
    }
}

fn cleanup_empty_dir(dir: &Path) {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.is_dir() && !is_link(&meta) {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// 路径比较用的规范化：统一反斜杠、去掉 `\\?\` / `\??\` / UNC 前缀、去尾部斜杠（不改大小写）。
fn normalize_win_path(path: &str) -> String {
    let mut text = path.trim().replace('/', "\\");
    for prefix in [r"\\?\UNC\", r"\\?\", r"\??\UNC\", r"\??\"] {
        if text.len() > prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix) {
            text = text[prefix.len()..].to_string();
            break;
        }
    }
    while text.len() > 1 && text.ends_with('\\') {
        text.pop();
    }
    text
}

/// 若 `target` 严格位于 `root` 之内，返回相对路径（保留原大小写）；否则返回 None。
fn relative_under(target: &str, root: &str) -> Option<String> {
    let target = normalize_win_path(target);
    let root = normalize_win_path(root);
    if root.is_empty() {
        return None;
    }
    let target_low = target.to_ascii_lowercase();
    let root_low = root.to_ascii_lowercase();
    let rest = target_low.strip_prefix(&root_low)?.strip_prefix('\\')?;
    if rest.is_empty() {
        return None;
    }
    // ascii 小写不改变字节长度，可直接按字节切回原大小写
    let rel = &target[target.len() - rest.len()..];
    if rel.split('\\').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return None;
    }
    Some(rel.to_string())
}

/// 便于比较的规范路径：存在时取 canonicalize 并去掉 `\\?\` 前缀，否则只做字符串规范化。
fn canonical_plain(path: &str) -> String {
    match fs::canonicalize(path) {
        Ok(p) => {
            let stripped = junction::strip_verbatim_prefix(&p);
            normalize_win_path(&stripped.to_string_lossy())
        }
        Err(_) => normalize_win_path(path),
    }
}

/// 确保新旧生效目录不互相包含（相等不算嵌套）。
pub fn ensure_not_nested(old_path: &str, new_path: &str) -> Result<(), String> {
    let old = canonical_plain(old_path);
    let new = canonical_plain(new_path);
    if relative_under(&old, &new).is_some() || relative_under(&new, &old).is_some() {
        return Err("新的 Mod 生效目录不能与旧的 Mod 生效目录互相包含".into());
    }
    Ok(())
}

/// 更改仓库 / 生效目录后自动重连联接的结果。
#[derive(Debug, Default, serde::Serialize)]
pub struct PakRelinkOutcome {
    /// 已重新连接 / 迁移的联接数量
    pub linked: usize,
    /// 因新仓库中没有对应 Mod 而移除的联接数量
    pub removed: usize,
    /// 被移除联接的「角色/Mod」列表
    pub removed_items: Vec<String>,
    /// 未能自动处理的项（含原因）
    pub skipped: Vec<String>,
}

/// 生效目录 / 仓库路径变更命令的返回：保存后的路径 + 联接自动处理结果。
#[derive(Debug, serde::Serialize)]
pub struct PakPathResult {
    pub path: String,
    pub relink: PakRelinkOutcome,
}

/// 列出根目录下真实的角色级文件夹（不跟随链接）。
fn real_role_dirs(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root) else { return out };
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        if meta.is_dir() && !is_link(&meta) {
            out.push((entry.file_name().to_string_lossy().into_owned(), entry.path()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 更改 Mod 仓库后调用：把生效目录中指向旧仓库的联接重连到新仓库中相同相对路径的 Mod；
/// 新仓库没有对应 Mod 的联接会被移除。只操作本管理器创建的目录联接，不移动任何 Mod 文件。
pub fn relink_active_for_repo_change(active: &Path, old_repo: &str, new_repo: &str) -> PakRelinkOutcome {
    let mut out = PakRelinkOutcome::default();
    if !active.is_dir() {
        return out;
    }
    let old_root = canonical_plain(old_repo);
    let new_root = canonical_plain(new_repo);
    if old_root.is_empty() || new_root.eq_ignore_ascii_case(&old_root) {
        return out;
    }
    for (role, role_dir) in real_role_dirs(active) {
        let Ok(entries) = fs::read_dir(&role_dir) else { continue };
        for entry in entries.flatten() {
            let slot = entry.path();
            let label = format!("{role}/{}", entry.file_name().to_string_lossy());
            let Ok(meta) = fs::symlink_metadata(&slot) else { continue };
            if !is_link(&meta) {
                continue;
            }
            let target = match junction::read_junction_target(&slot) {
                Ok(Some(target)) => target,
                Ok(None) => {
                    out.skipped.push(format!("{label}（不是目录联接，未改动）"));
                    continue;
                }
                Err(e) => {
                    out.skipped.push(format!("{label}（读取联接失败：{e}）"));
                    continue;
                }
            };
            // 不是指向旧仓库的联接（外部链接等）保持原样
            let Some(rel) = relative_under(&target, &old_root) else { continue };
            let new_target = Path::new(&new_root).join(&rel);
            let target_ok = fs::symlink_metadata(&new_target)
                .map(|m| m.is_dir() && !is_link(&m))
                .unwrap_or(false);
            if !target_ok {
                match fs::remove_dir(&slot) {
                    Ok(()) => {
                        out.removed += 1;
                        out.removed_items.push(label);
                    }
                    Err(e) => out.skipped.push(format!("{label}（新仓库无对应 Mod，移除旧联接失败：{e}）")),
                }
                continue;
            }
            if let Err(e) = fs::remove_dir(&slot) {
                out.skipped.push(format!("{label}（移除旧联接失败：{e}）"));
                continue;
            }
            match junction::create_junction(&slot, &new_target) {
                Ok(()) => out.linked += 1,
                Err(e) => {
                    // 尽力恢复原联接，避免留下缺失
                    let restored = junction::create_junction(&slot, Path::new(&target)).is_ok();
                    out.skipped.push(format!(
                        "{label}（重连失败：{e}{}）",
                        if restored { "，已恢复原联接" } else { "，原联接已移除" }
                    ));
                }
            }
        }
        cleanup_empty_dir(&role_dir);
    }
    out
}

/// 更改 Mod 生效目录后调用：把旧生效目录中指向本仓库的联接迁移到新生效目录（在新目录重建联接并移除旧联接）。
/// 仓库文件不动；新目录中已有同名实体文件夹/其它联接时跳过该项并保留旧联接。
pub fn migrate_active_junctions(old_active: &Path, new_active: &Path, repo: &str) -> PakRelinkOutcome {
    let mut out = PakRelinkOutcome::default();
    let old_root = canonical_plain(&old_active.to_string_lossy());
    let new_root = canonical_plain(&new_active.to_string_lossy());
    if !old_active.is_dir() || old_root.is_empty() || new_root.eq_ignore_ascii_case(&old_root) {
        return out;
    }
    let repo_root = canonical_plain(repo);
    if repo_root.is_empty() {
        return out;
    }
    if relative_under(&new_root, &old_root).is_some() || relative_under(&old_root, &new_root).is_some() {
        out.skipped.push("新旧生效目录互相包含，未自动迁移联接".into());
        return out;
    }
    let new_active_path = Path::new(&new_root);
    for (role, role_dir) in real_role_dirs(old_active) {
        let Ok(entries) = fs::read_dir(&role_dir) else { continue };
        for entry in entries.flatten() {
            let slot = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let label = format!("{role}/{name}");
            let Ok(meta) = fs::symlink_metadata(&slot) else { continue };
            if !is_link(&meta) {
                continue;
            }
            let target = match junction::read_junction_target(&slot) {
                Ok(Some(target)) => target,
                Ok(None) => continue,
                Err(e) => {
                    out.skipped.push(format!("{label}（读取联接失败：{e}）"));
                    continue;
                }
            };
            // 只迁移指向本仓库的联接；外部联接保持原样
            if relative_under(&target, &repo_root).is_none() {
                continue;
            }
            let dest = new_active_path.join(&role).join(&name);
            match fs::symlink_metadata(&dest) {
                Ok(existing) => {
                    if is_link(&existing) {
                        let same = junction::read_junction_target(&dest)
                            .ok()
                            .flatten()
                            .is_some_and(|t| normalize_win_path(&t).eq_ignore_ascii_case(&normalize_win_path(&target)));
                        if same {
                            match fs::remove_dir(&slot) {
                                Ok(()) => out.linked += 1,
                                Err(e) => out.skipped.push(format!("{label}（新目录已有同一联接，但移除旧联接失败：{e}）")),
                            }
                        } else {
                            out.skipped.push(format!("{label}（新生效目录已存在指向其它位置的联接）"));
                        }
                    } else {
                        out.skipped.push(format!("{label}（新生效目录已存在同名文件或文件夹）"));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match junction::create_junction(&dest, Path::new(&target)) {
                        Ok(()) => match fs::remove_dir(&slot) {
                            Ok(()) => out.linked += 1,
                            Err(e) => out.skipped.push(format!("{label}（新目录已建立联接，但移除旧联接失败：{e}）")),
                        },
                        Err(e) => out.skipped.push(format!("{label}（创建新联接失败：{e}）")),
                    }
                }
                Err(e) => out.skipped.push(format!("{label}（检查新生效目录失败：{e}）")),
            }
        }
        cleanup_empty_dir(&role_dir);
    }
    out
}

#[cfg(test)]
mod relink_tests {
    use super::*;

    #[test]
    fn relative_under_matches_strict_child_paths() {
        assert_eq!(relative_under(r"C:\Repo\角色\Mod", r"c:\repo").as_deref(), Some(r"角色\Mod"));
        assert_eq!(relative_under(r"\\?\C:\Repo\x", r"C:\repo").as_deref(), Some("x"));
        assert_eq!(relative_under(r"C:\Repo2\角色", r"C:\Repo"), None);
        assert_eq!(relative_under(r"C:\Repo", r"C:\Repo"), None);
        assert_eq!(relative_under(r"C:\Repo\..\evil", r"C:\Repo"), None);
        assert_eq!(relative_under("/mnt/repo/a", "/mnt/repo").as_deref(), Some("a"));
    }

    #[test]
    #[cfg(windows)]
    fn migrates_and_relinks_junctions() -> Result<(), Box<dyn std::error::Error>> {
        let base = tempfile::tempdir()?;
        let old_repo = base.path().join("repo-old");
        let new_repo = base.path().join("repo-new");
        let empty_repo = base.path().join("empty-repo");
        let active_old = base.path().join("active-old");
        let active_new = base.path().join("active-new");
        let old_mod = old_repo.join("角色").join("ModA");
        let new_mod = new_repo.join("角色").join("ModA");
        fs::create_dir_all(old_mod.join("Content"))?;
        fs::create_dir_all(new_mod.join("Content"))?;
        fs::create_dir_all(active_old.join("角色"))?;
        fs::create_dir_all(active_new.join("角色"))?;

        let slot_old = active_old.join("角色").join("ModA");
        junction::create_junction(&slot_old, &old_mod)?;

        let old_repo_root = canonical_plain(&old_repo.to_string_lossy());
        let new_repo_root = canonical_plain(&new_repo.to_string_lossy());
        let old_active_root = canonical_plain(&active_old.to_string_lossy());
        let new_active_root = canonical_plain(&active_new.to_string_lossy());

        // 1) 更改生效目录：联接从旧目录迁移到新目录
        let migrated = migrate_active_junctions(Path::new(&old_active_root), Path::new(&new_active_root), &old_repo_root);
        assert_eq!((migrated.linked, migrated.removed, migrated.skipped.len()), (1, 0, 0), "{migrated:?}");
        assert!(fs::symlink_metadata(&slot_old).is_err(), "旧联接应已移除");
        let slot_new = active_new.join("角色").join("ModA");
        let target_after_migrate = junction::read_junction_target(&slot_new)?.expect("新联接应存在");
        assert_eq!(
            normalize_win_path(&target_after_migrate).to_ascii_lowercase(),
            canonical_plain(&old_mod.to_string_lossy()).to_ascii_lowercase()
        );

        // 2) 更改仓库：新目录中的联接改为指向新仓库的对应 Mod
        let relinked = relink_active_for_repo_change(Path::new(&new_active_root), &old_repo_root, &new_repo_root);
        assert_eq!((relinked.linked, relinked.removed, relinked.skipped.len()), (1, 0, 0), "{relinked:?}");
        let target_after_relink = junction::read_junction_target(&slot_new)?.expect("联接应仍存在");
        assert_eq!(
            normalize_win_path(&target_after_relink).to_ascii_lowercase(),
            canonical_plain(&new_mod.to_string_lossy()).to_ascii_lowercase()
        );

        // 3) 再换到一个没有对应 Mod 的仓库：旧联接被移除并记录
        let empty_root = normalize_win_path(&empty_repo.to_string_lossy());
        let removed_case = relink_active_for_repo_change(Path::new(&new_active_root), &new_repo_root, &empty_root);
        assert_eq!((removed_case.linked, removed_case.removed), (0, 1), "{removed_case:?}");
        assert_eq!(removed_case.removed_items, vec!["角色/ModA".to_string()]);
        assert!(removed_case.skipped.is_empty(), "{removed_case:?}");
        assert!(fs::symlink_metadata(&slot_new).is_err(), "缺失对应 Mod 时联接应已移除");
        Ok(())
    }
}

fn contains_any_link(dir: &Path) -> Result<bool, String> {
    let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if is_link(&meta) { return Ok(true); }
    if !meta.is_dir() { return Ok(false); }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let child_meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if is_link(&child_meta) { return Ok(true); }
        if child_meta.is_dir() && contains_any_link(&entry.path())? { return Ok(true); }
    }
    Ok(false)
}

/// 递归收集 Mod 目录下的 PAK 文件组：(所在目录, 小写文件名主干) -> 扩展名集合。
/// 一个 Mod 必须至少包含一个 .pak / .ucas / .utoc 文件。
fn scan_mod_files(dir: &Path) -> Result<BTreeMap<(PathBuf, String), BTreeSet<String>>, String> {
    fn visit(dir: &Path, found: &mut BTreeMap<(PathBuf, String), BTreeSet<String>>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if is_link(&fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?) { return Err(format!("不支持链接: {}", entry.path().display())); }
            if ty.is_dir() { visit(&entry.path(), found)?; }
            else if ty.is_file() {
                let p = entry.path();
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
                if ["pak", "ucas", "utoc"].contains(&ext.as_str()) {
                    let stem = p.file_stem().and_then(|x| x.to_str()).ok_or("文件名不是有效文本")?.to_lowercase();
                    let parent = p.parent().ok_or("文件路径无父目录")?.to_path_buf();
                    if !found.entry((parent, stem)).or_default().insert(ext) { return Err("存在大小写冲突的 PAK 文件".into()); }
                }
            }
        }
        Ok(())
    }
    let mut found = BTreeMap::new();
    visit(dir, &mut found)?;
    // 与加载器（Aurora）的判定保持一致：目录内只要存在 .pak / .ucas / .utoc 文件即视为 Mod，
    // 不强制三件套齐全（传统单个 .pak、IoStore 三件套、或仅有 .ucas/.utoc 均接受）。
    if found.is_empty() { return Err("未找到 PAK 文件（.pak / .ucas / .utoc）".into()); }
    Ok(found)
}

fn groups(dir: &Path) -> Result<usize, String> {
    Ok(scan_mod_files(dir)?.len())
}

/// 统计文件组并给出非阻断的完整性提示（缺组件时仍允许启用，只提醒用户）。
fn inspect_pak_files(dir: &Path) -> Result<(usize, Option<String>), String> {
    let found = scan_mod_files(dir)?;
    let mut missing_pak = 0usize;
    let mut missing_ucas = 0usize;
    let mut missing_utoc = 0usize;
    for exts in found.values() {
        let has_pak = exts.contains("pak");
        let has_ucas = exts.contains("ucas");
        let has_utoc = exts.contains("utoc");
        // 单个 .pak（无 ucas/utoc）视为传统完整包，不提示；只有出现配对组件时才检查是否成对。
        if !has_pak { missing_pak += 1; }
        if has_utoc && !has_ucas { missing_ucas += 1; }
        if has_ucas && !has_utoc { missing_utoc += 1; }
    }
    // 只有 .utas/.utoc 的组（无 .pak）只提示缺 .pak；有 .pak 的组缺 ucas/utoc 才提示配对组件
    let mut parts = Vec::new();
    if missing_pak > 0 { parts.push(format!("{missing_pak} 个文件组缺少 .pak（仅有 .ucas/.utoc）")); }
    if missing_ucas > 0 { parts.push(format!("{missing_ucas} 个文件组缺少同名 .ucas")); }
    if missing_utoc > 0 { parts.push(format!("{missing_utoc} 个文件组缺少同名 .utoc")); }
    let warning = if parts.is_empty() { None } else { Some(format!("文件组可能不完整：{}", parts.join("；"))) };
    Ok((found.len(), warning))
}

fn safe_child(root: &Path, character: &str, name: &str) -> Result<PathBuf, String> {
    let character = segment(character)?; let name = segment(name)?;
    let char_path = root.join(character);
    match fs::symlink_metadata(&char_path) {
        Ok(meta) => {
            if is_link(&meta) || !meta.is_dir() { return Err("角色目录不是安全的普通文件夹".into()); }
            let canonical = fs::canonicalize(&char_path).map_err(|e| e.to_string())?;
            if !canonical.starts_with(root) { return Err("角色目录超出根目录".into()); }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("检查角色目录失败: {e}")),
    }
    Ok(char_path.join(name))
}

fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir(target).map_err(|e| format!("创建目标目录失败: {e}"))?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?; let ty = entry.file_type().map_err(|e| e.to_string())?;
        let to = target.join(entry.file_name());
        if is_link(&fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?) { return Err("不支持导入链接或重解析点".into()); }
        if ty.is_dir() { copy_tree(&entry.path(), &to)?; }
        else if ty.is_file() { fs::copy(entry.path(), to).map_err(|e| format!("复制失败: {e}"))?; }
        else { return Err("不支持特殊文件".into()); }
    }
    Ok(())
}

/// 在 Mod 目录及其子目录中查找预览图，返回相对 Mod 目录的路径（`/` 分隔，找不到为空）。
/// 优先 `preview.*`，其次 `_cover.*`、`cover.*`；都没有时回退最浅层的第一张图片。跳过链接，最深 8 层。
fn find_pak_cover(dir: &Path) -> String {
    const PREFERRED: [&str; 9] = ["preview.png", "preview.jpg", "preview.webp", "_cover.png", "_cover.jpg", "_cover.webp", "cover.png", "cover.jpg", "cover.webp"];
    const MAX_DEPTH: usize = 8;
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((dir.to_path_buf(), 0usize, String::new()));
    let mut images: Vec<(usize, String)> = Vec::new();
    while let Some((current, depth, relative)) = queue.pop_front() {
        if depth >= MAX_DEPTH { continue; }
        let Ok(entries) = fs::read_dir(&current) else { continue };
        let mut subdirs: Vec<(PathBuf, usize, String)> = Vec::new();
        for entry in entries.flatten() {
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else { continue };
            if is_link(&metadata) { continue; }
            let name = match entry.file_name().into_string() { Ok(name) => name, Err(_) => continue };
            let child = if relative.is_empty() { name.clone() } else { format!("{relative}/{name}") };
            if metadata.is_dir() { subdirs.push((entry.path(), depth + 1, child)); }
            else if metadata.is_file() && ["png", "jpg", "jpeg", "webp"].iter().any(|ext| name.to_ascii_lowercase().ends_with(&format!(".{ext}"))) {
                images.push((depth, child));
            }
        }
        queue.extend(subdirs);
    }
    images.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase())));
    for name in PREFERRED {
        if let Some((_, found)) = images.iter().find(|(_, candidate)| candidate.rsplit('/').next().is_some_and(|file| file.eq_ignore_ascii_case(name))) {
            return found.clone();
        }
    }
    images.first().map(|(_, found)| found.clone()).unwrap_or_default()
}

/// 为市场安装的 PAK 保存封面；保留压缩包中已有的预览图片。
pub(crate) fn save_market_cover(repo: &str, character: &str, name: &str, bytes: &[u8], ext: &str) -> Result<(), String> {
    use std::io::Write;
    if !["png", "jpg", "webp"].contains(&ext) { return Err("不支持的封面格式".into()); }
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(repo)?;
    let dir = safe_child(&r, character, name)?;
    let metadata = fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || is_link(&metadata) { return Err("Mod 不是普通目录".into()); }
    if !find_pak_cover(&dir).is_empty() { return Ok(()); }
    let target = dir.join(format!("_cover.{ext}"));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(target).map_err(|e| format!("创建封面失败: {e}"))?;
    file.write_all(bytes).map_err(|e| format!("写入封面失败: {e}"))
}

/// 列出 Mod 仓库中实际存在的角色文件夹（包括空文件夹）。
#[tauri::command]
pub fn pak_list_characters(repo: String) -> Result<Vec<String>, String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(r).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if is_link(&meta) { return Err(format!("角色目录包含链接或重解析点: {}", entry.path().display())); }
        if meta.is_dir() { names.insert(entry.file_name().to_string_lossy().into_owned()); }
    }
    Ok(names.into_iter().collect())
}

/// 在 Mod 仓库创建空角色文件夹，不覆盖现有目录。
#[tauri::command]
pub fn pak_add_character(repo: String, name: String) -> Result<(), String> {
    let name = segment(name.trim())?;
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    match fs::symlink_metadata(r.join(name)) {
        Ok(_) => return Err("角色目录已存在".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.to_string()),
    }
    fs::create_dir(r.join(name)).map_err(|e| format!("创建角色目录失败: {e}"))
}

pub fn pak_scan_blocking(repo: String, active: String) -> Result<Vec<PakEntry>, String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(&repo, &active)?;
    let active_exists = a.exists();
    let mut output: Vec<PakEntry> = Vec::new();
    for c in fs::read_dir(&r).map_err(|e| e.to_string())? {
        let c = c.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(c.path()).map_err(|e| e.to_string())?;
        if is_link(&meta) { return Err(format!("角色目录包含链接或重解析点: {}", c.path().display())); }
        if !meta.is_dir() { continue; }
        let character = c.file_name().to_string_lossy().to_string();
        for m in fs::read_dir(c.path()).map_err(|e| e.to_string())? {
            let m = m.map_err(|e| e.to_string())?;
            let meta = fs::symlink_metadata(m.path()).map_err(|e| e.to_string())?;
            if !meta.is_dir() && !is_link(&meta) { continue; }
            let mod_name = m.file_name().to_string_lossy().to_string();
            let modified = meta.modified().ok().and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or_default();
            if is_link(&meta) {
                output.push(PakEntry {
                    character: character.clone(),
                    name: mod_name,
                    enabled: false,
                    groups: 0,
                    error: Some("仓库目录内不支持链接或重解析点".into()),
                    warning: None,
                    conflict: false,
                    modified,
                    cover: String::new(),
                });
                continue;
            }
            let (count, error, warning) = match inspect_pak_files(&m.path()) {
                Ok((count, warning)) => (count, None, warning),
                Err(error) => (0, Some(error), None),
            };
            let (enabled, conflict) = if !active_exists {
                (false, false)
            } else {
                let slot = safe_child(&a, &character, &mod_name)?;
                match junction::inspect_active_slot(&slot, &r)? {
                    ActiveSlot::Absent => (false, false),
                    ActiveSlot::JunctionToRepo { canonical_target } => {
                        let canon_mod = fs::canonicalize(m.path()).map_err(|e| e.to_string())?;
                        if canonical_target == canon_mod { (true, false) } else { (false, true) }
                    }
                    ActiveSlot::DanglingJunctionToRepo | ActiveSlot::ForeignLink(_) | ActiveSlot::RealDir | ActiveSlot::OtherFile => (false, true),
                }
            };
            let cover = find_pak_cover(&m.path());
            output.push(PakEntry { character: character.clone(), name: mod_name, enabled, groups: count, error, warning, conflict, modified, cover });
        }
    }
    let mut counts = BTreeMap::new();
    for e in &output { *counts.entry((e.character.to_lowercase(), e.name.to_lowercase())).or_insert(0usize) += 1; }
    for e in &mut output {
        if counts.get(&(e.character.to_lowercase(), e.name.to_lowercase())).copied().unwrap_or(0) > 1 {
            e.conflict = true;
        }
    }
    output.sort_by(|a, b| (&a.character, &a.name, a.enabled).cmp(&(&b.character, &b.name, b.enabled)));
    Ok(output)
}

#[tauri::command]
pub async fn pak_scan(repo: String, active: String) -> Result<Vec<PakEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || pak_scan_blocking(repo, active))
        .await
        .map_err(|e| format!("扫描任务异常: {e}"))?
}

fn has_unmanaged_pak(dir: &Path) -> Result<bool, String> {
    let meta = fs::symlink_metadata(dir).map_err(|e| format!("检查 PAK 目录失败: {e}"))?;
    if is_link(&meta) { return Ok(false); }
    if meta.is_file() { return Ok(dir.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pak"))); }
    if !meta.is_dir() { return Ok(false); }
    for entry in fs::read_dir(dir).map_err(|e| format!("扫描 PAK 目录失败: {e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if has_unmanaged_pak(&entry.path())? { return Ok(true); }
    }
    Ok(false)
}

/// 只读检查生效目录中的实体 PAK，跳过所有目录联接。
#[tauri::command]
pub async fn pak_has_unmanaged_pak(active: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        match fs::symlink_metadata(&active) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("检查生效目录失败: {e}")),
            Ok(meta) if is_link(&meta) || !meta.is_dir() => Err("生效目录不是普通文件夹".into()),
            Ok(_) => has_unmanaged_pak(Path::new(&active)),
        }
    }).await.map_err(|e| format!("扫描任务异常: {e}"))?
}

/// 游戏生效目录中尚未纳管（非目录联接）的实体 Mod 文件夹。
#[derive(Serialize)]
pub struct UnmanagedPakEntry {
    pub character: String,
    pub name: String,
    pub conflict_in_repo: bool,
}

/// 一键迁移生效目录旧版实体 Mod 到仓库的结果。
#[derive(Serialize)]
pub struct PakMigrationResult {
    pub migrated: Vec<String>,
    pub skipped: Vec<String>,
}

/// 列出游戏生效目录（Paks\MOD）中非目录联接的实体 Mod 文件夹。
#[tauri::command]
pub async fn pak_list_unmanaged(repo: String, active: String) -> Result<Vec<UnmanagedPakEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || pak_list_unmanaged_blocking(&repo, &active))
        .await
        .map_err(|e| format!("扫描未纳管 Mod 异常: {e}"))?
}

pub fn pak_list_unmanaged_blocking(repo: &str, active: &str) -> Result<Vec<UnmanagedPakEntry>, String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(repo, active)?;
    if !a.exists() { return Ok(Vec::new()); }
    let mut out = Vec::new();
    for c in fs::read_dir(&a).map_err(|e| e.to_string())? {
        let c = c.map_err(|e| e.to_string())?;
        let cmeta = fs::symlink_metadata(c.path()).map_err(|e| e.to_string())?;
        if is_link(&cmeta) || !cmeta.is_dir() { continue; }
        let character = c.file_name().to_string_lossy().into_owned();
        let mut children = fs::read_dir(c.path()).map_err(|e| e.to_string())?.peekable();
        let has_role_files = fs::read_dir(c.path()).map_err(|e| e.to_string())?
            .any(|entry| entry.ok().and_then(|e| fs::symlink_metadata(e.path()).ok()).is_some_and(|meta| meta.is_file() && !is_link(&meta)));
        if children.peek().is_none() || has_role_files {
            let conflict_in_repo = match segment(&character) {
                Ok(name) => match fs::symlink_metadata(r.join(name)) {
                    Ok(meta) if meta.is_dir() && !is_link(&meta) && !has_role_files => continue,
                    Ok(meta) if meta.is_dir() && !is_link(&meta) => false,
                    Ok(_) => true,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                    Err(e) => return Err(format!("检查仓库角色目录失败: {e}")),
                },
                Err(_) => true,
            };
            out.push(UnmanagedPakEntry { character: character.clone(), name: String::new(), conflict_in_repo });
        }
        for m in children {
            let m = m.map_err(|e| e.to_string())?;
            if let ActiveSlot::RealDir = junction::inspect_active_slot(&m.path(), &r)? {
                let name = m.file_name().to_string_lossy().into_owned();
                let conflict_in_repo = match safe_child(&r, &character, &name) {
                    Ok(path) => match fs::symlink_metadata(path) {
                        Ok(meta) => is_link(&meta) || !meta.is_dir(),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                        Err(e) => return Err(format!("检查仓库冲突失败: {e}")),
                    },
                    Err(_) => true,
                };
                out.push(UnmanagedPakEntry { character: character.clone(), name, conflict_in_repo });
            }
        }
    }
    out.sort_by(|x, y| (&x.character, &x.name).cmp(&(&y.character, &y.name)));
    Ok(out)
}

/// 将游戏生效目录中的旧版实体 Mod 迁移到 Mod 仓库，并在原位创建 NTFS 目录联接保持启用。
#[tauri::command]
pub async fn pak_migrate_legacy(repo: String, active: String, selected: Vec<String>) -> Result<PakMigrationResult, String> {
    tauri::async_runtime::spawn_blocking(move || pak_migrate_legacy_selected(&repo, &active, &selected))
        .await
        .map_err(|e| format!("迁移旧版 Mod 异常: {e}"))?
}

#[cfg(test)]
pub fn pak_migrate_legacy_blocking(repo: &str, active: &str) -> Result<PakMigrationResult, String> {
    let entries = pak_list_unmanaged_blocking(repo, active)?;
    let selected: Vec<_> = entries.iter().map(|e| format!("{}/{}", e.character, e.name)).collect();
    pak_migrate_legacy_selected(repo, active, &selected)
}

fn pak_migrate_legacy_selected(repo: &str, active: &str, selected: &[String]) -> Result<PakMigrationResult, String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(repo, active)?;
    if !a.exists() { return Ok(PakMigrationResult { migrated: Vec::new(), skipped: Vec::new() }); }
    junction::ensure_ntfs_volume(&a)?;

    let mut result = PakMigrationResult { migrated: Vec::new(), skipped: Vec::new() };
    let mut char_dirs = Vec::new();
    for c in fs::read_dir(&a).map_err(|e| e.to_string())? {
        let c = c.map_err(|e| e.to_string())?;
        let cmeta = fs::symlink_metadata(c.path()).map_err(|e| e.to_string())?;
        if is_link(&cmeta) || !cmeta.is_dir() { continue; }
        char_dirs.push((c.file_name().to_string_lossy().into_owned(), c.path()));
    }

    for (character, active_char_dir) in char_dirs {
        let Ok(char_seg) = segment(&character) else { continue };
        let repo_char_dir = r.join(char_seg);
        let empty_label = format!("{character}/");
        if selected.contains(&empty_label) {
            match migrate_character_files(&active_char_dir, &repo_char_dir) {
                Ok(()) => result.migrated.push(empty_label),
                Err(e) => result.skipped.push(format!("{empty_label}（{e}）")),
            }
        }
        let mut mod_entries = Vec::new();
        for m in fs::read_dir(&active_char_dir).map_err(|e| e.to_string())? {
            let m = m.map_err(|e| e.to_string())?;
            if let ActiveSlot::RealDir = junction::inspect_active_slot(&m.path(), &r)? {
                mod_entries.push((m.file_name().to_string_lossy().into_owned(), m.path()));
            }
        }
        // 旧角色封面保持原位，不在迁移期间移动或覆盖。

        for (mod_name, src_mod) in mod_entries {
            let label = format!("{character}/{mod_name}");
            if !selected.contains(&label) { continue; }
            let Ok(name_seg) = segment(&mod_name) else {
                result.skipped.push(format!("{label}（目录名包含非法字符）"));
                continue;
            };
            if contains_any_link(&src_mod)? {
                result.skipped.push(format!("{label}（内部包含链接或重解析点）"));
                continue;
            }
            let repo_mod = safe_child(&r, char_seg, name_seg)?;
            match fs::symlink_metadata(&repo_mod) {
                Ok(meta) if meta.is_dir() && !is_link(&meta) => {
                    match merge_existing_mod(&src_mod, &repo_mod, &r, &a) {
                        Ok(()) => result.migrated.push(label),
                        Err(e) => result.skipped.push(format!("{label}（合并失败：{e}）")),
                    }
                    continue;
                }
                Ok(_) => {
                    result.skipped.push(format!("{label}（仓库目标不是普通目录）"));
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(format!("检查仓库目录失败: {e}")),
            }
            fs::create_dir_all(&repo_char_dir).map_err(|e| format!("创建仓库角色目录失败: {e}"))?;
            if let Err(e) = migrate_one_with_backup(&src_mod, &repo_mod, &a) {
                result.skipped.push(format!("{label}（{e}）"));
                continue;
            }
            result.migrated.push(label);
        }
    }
    Ok(result)
}

// Copy role-level files without deleting originals or overwriting existing repository files.
fn migrate_character_files(source: &Path, target: &Path) -> Result<(), String> {
    match fs::create_dir(target) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(target).map_err(|e| e.to_string())?;
            if is_link(&meta) || !meta.is_dir() { return Err("仓库角色路径不是普通目录".into()); }
        }
        Err(e) => return Err(format!("创建仓库角色目录失败: {e}")),
    }
    let mut conflicts = Vec::new();
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if is_link(&meta) || !meta.is_file() { continue; }
        let dest = target.join(entry.file_name());
        let mut out = match fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                conflicts.push(entry.file_name().to_string_lossy().into_owned());
                continue;
            }
            Err(e) => return Err(format!("创建目标文件失败: {e}")),
        };
        let mut input = fs::File::open(entry.path()).map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut out).map_err(|e| format!("复制角色文件失败，原文件保留: {e}"))?;
        use std::io::Write;
        out.flush().map_err(|e| format!("写入角色文件失败，原文件保留: {e}"))?;
    }
    if !conflicts.is_empty() { return Err(format!("仓库已有同名文件，未覆盖：{}；原文件保留", conflicts.join("、"))); }
    Ok(())
}

// Build a merged copy without touching either original tree; active files take precedence.
fn build_merged_copy(source: &Path, target: &Path, output: &Path) -> Result<(), String> {
    fn overlay(src: &Path, dst: &Path) -> Result<(), String> {
        for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let dest = dst.join(entry.file_name());
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if is_link(&meta) { return Err(format!("源目录包含链接: {}", path.display())); }
            match fs::symlink_metadata(&dest) {
                Ok(existing) if is_link(&existing) => return Err(format!("仓库包含链接: {}", dest.display())),
                Ok(existing) if meta.is_dir() && existing.is_dir() => overlay(&path, &dest)?,
                Ok(existing) if meta.is_file() && existing.is_file() => { fs::copy(&path, &dest).map_err(|e| e.to_string())?; },
                Ok(_) => return Err(format!("目录与文件类型冲突: {}", dest.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && meta.is_dir() => {
                    fs::create_dir(&dest).map_err(|e| e.to_string())?;
                    overlay(&path, &dest)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && meta.is_file() => { fs::copy(&path, &dest).map_err(|e| e.to_string())?; },
                Err(e) => return Err(format!("无法合并文件: {e}")),
            }
        }
        Ok(())
    }
    copy_tree(target, output)?;
    overlay(source, output)?;
    verify_copied_tree(source, output)?;
    Ok(())
}

fn merge_existing_mod(source: &Path, target: &Path, repo_root: &Path, active_root: &Path) -> Result<(), String> {
    // A sibling of the repository cannot be mistaken for a character or Mod.
    let repo_parent = repo_root.parent().ok_or("无法确定仓库外备份位置")?;
    let repo_backup_dir = tempfile::Builder::new().prefix(".pak-repo-backup-").tempdir_in(repo_parent)
        .map_err(|e| format!("创建仓库备份目录失败: {e}"))?.keep();
    let merged = repo_backup_dir.join("merged");
    let repo_backup = repo_backup_dir.join("original");
    build_merged_copy(source, target, &merged)?;
    // Preserve the entire original target via an atomic same-volume rename.
    fs::rename(target, &repo_backup).map_err(|e| format!("备份原仓库失败: {e}"))?;
    if let Err(e) = fs::rename(&merged, target) {
        return match fs::rename(&repo_backup, target) {
            Ok(()) => Err(format!("保存合并副本失败，仓库已恢复: {e}")),
            Err(restore) => Err(format!("保存合并副本失败: {e}；仓库恢复失败: {restore}；备份: {}", repo_backup.display())),
        };
    }
    activate_verified_copy(source, target, repo_root, active_root)
        .map_err(|e| format!("{e}；原仓库备份: {}", repo_backup.display()))
}

// 复制并双向校验后，先将源目录移到游戏 MOD 目录之外；始终保留备份。
fn migrate_one_with_backup(source: &Path, target: &Path, active_root: &Path) -> Result<(), String> {
    let target_parent = target.parent().ok_or("仓库路径无父目录")?;
    let staging = tempfile::Builder::new().prefix(".pak-migrate-").tempdir_in(target_parent)
        .map_err(|e| format!("无法创建仓库暂存目录: {e}"))?;
    let copy = staging.path().join("content");
    copy_tree(source, &copy)?;
    verify_copied_tree(source, &copy)?;
    verify_copied_tree(&copy, source)?;
    if fs::symlink_metadata(target).is_ok() { return Err("仓库目标已存在，未覆盖".into()); }
    fs::rename(&copy, target).map_err(|e| format!("无法保存仓库副本: {e}"))?;
    if let Err(e) = verify_copied_tree(source, target).and_then(|()| verify_copied_tree(target, source)) {
        return Err(format!("源文件发生变化或校验失败，原文件保留；仓库副本位于 {}: {e}", target.display()));
    }
    let repo_root = target.parent().and_then(Path::parent).ok_or("无法确定仓库根目录")?;
    activate_verified_copy(source, target, repo_root, active_root)
}

// The saved original is deliberately retained if any step cannot be verified.
fn activate_verified_copy(source: &Path, target: &Path, repo_root: &Path, active_root: &Path) -> Result<(), String> {
    verify_copied_tree(source, target)?;
    let backup_parent = active_root.parent().and_then(Path::parent).ok_or("无法确定暂存位置")?;
    let staging = tempfile::Builder::new().prefix(".pak-legacy-backup-").tempdir_in(backup_parent)
        .map_err(|e| format!("创建暂存目录失败，原目录保留: {e}"))?.keep();
    let original = staging.join("original");
    fs::rename(source, &original).map_err(|e| format!("暂存原目录失败: {e}"))?;
    // Recheck after the rename to catch changes made during the initial copy.
    if let Err(e) = verify_copied_tree(&original, target) {
        return match fs::rename(&original, source) {
            Ok(()) => Err(format!("暂存后校验失败，原目录已恢复: {e}")),
            Err(restore) => Err(format!("暂存后校验失败: {e}；恢复失败: {restore}；原目录位于 {}", original.display())),
        };
    }
    if let Err(e) = junction::create_junction(source, target) {
        return match fs::rename(&original, source) {
            Ok(()) => Err(format!("创建联接失败，原目录已恢复: {e}")),
            Err(restore) => Err(format!("创建联接失败: {e}；恢复失败: {restore}；原目录位于 {}", original.display())),
        };
    }
    let verified = match (fs::canonicalize(repo_root), fs::canonicalize(target)) {
        (Ok(repo), Ok(expected)) => match junction::inspect_active_slot(source, &repo) {
            Ok(ActiveSlot::JunctionToRepo { canonical_target }) if canonical_target == expected => verify_copied_tree(&original, source),
            _ => Err("无法确认联接指向预期仓库目录".into()),
        },
        _ => Err("无法解析仓库目录或目标路径".into()),
    };
    if let Err(e) = verified {
        return Err(format!("联接验证失败: {e}；原目录保留于 {}，请勿删除", original.display()));
    }
    // Do not discard the only original if the tree contains links or changed during verification.
    if contains_any_link(&original)? { return Err(format!("暂存目录出现链接，已停止清理；原目录: {}", original.display())); }
    fs::remove_dir_all(&original).map_err(|e| format!("联接已创建，但暂存清理未完成: {e}；剩余文件: {}", original.display()))?;
    fs::remove_dir(&staging).map_err(|e| format!("联接已创建，原件已清理，但空暂存目录清理失败: {e}；目录: {}", staging.display()))?;
    Ok(())
}

fn extract_pak_zip(source: &Path, target: &Path) -> Result<(), String> {
    use crate::import_mod::{ARCHIVE_MAX_BYTES, ARCHIVE_MAX_FILES, PASSWORD_HINT};
    use std::io::{Read, Write};
    let file = fs::File::open(source).map_err(|e| format!("打开 ZIP 失败: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("读取 ZIP 失败: {e}"))?;
    if zip.len() > ARCHIVE_MAX_FILES { return Err(format!("ZIP 文件数量超过 {ARCHIVE_MAX_FILES} 个限制")); }
    fs::create_dir(target).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("读取 ZIP 条目失败: {e}"))?;
        if entry.encrypted() { return Err(PASSWORD_HINT.into()); }
        let path = entry.enclosed_name().ok_or("ZIP 包含不安全路径")?;
        for part in path.components() {
            match part { Component::Normal(s) => { segment(s.to_str().ok_or("ZIP 文件名不是有效文本")?)?; }, _ => return Err("ZIP 包含不安全路径".into()) }
        }
        if entry.unix_mode().is_some_and(|mode| mode & 0o170000 != 0 && mode & 0o170000 != 0o100000 && mode & 0o170000 != 0o040000) { return Err("ZIP 包含链接或特殊文件".into()); }
        total = total.checked_add(entry.size()).ok_or("ZIP 解压大小超限")?;
        if total > ARCHIVE_MAX_BYTES { return Err("ZIP 解压大小超过 8 GiB 限制".into()); }
        let dest = target.join(path);
        if entry.is_dir() { fs::create_dir_all(&dest).map_err(|e| e.to_string())?; continue; }
        fs::create_dir_all(dest.parent().ok_or("ZIP 路径无效")?).map_err(|e| e.to_string())?;
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&dest).map_err(|e| format!("ZIP 文件冲突或无法写入: {e}"))?;
        let expected = entry.size();
        let copied = std::io::copy(&mut entry.by_ref().take(expected.saturating_add(1)), &mut output).map_err(|e| format!("解压 ZIP 失败: {e}"))?;
        if copied != expected { return Err("ZIP 解压大小不一致".into()); }
        output.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 校验解压内容：递归找到包含 Mod 文件的目录（取 .pak/.ucas/.utoc 最多的），要求其中的 Mod 文件有效。
/// 嵌套结构原样保留，不移动文件。
fn validate_pak_tree(root: &Path) -> Result<(), String> {
    let mut best: Option<(usize, PathBuf)> = None;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut mod_file_count = 0usize;
        let mut subdirs = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if is_link(&meta) { return Err(format!("压缩包内包含链接: {}", entry.path().display())); }
            if meta.is_dir() { subdirs.push(entry.path()); }
            else if meta.is_file() && entry.path().extension().and_then(|e| e.to_str()).is_some_and(|e| ["pak", "ucas", "utoc"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
                mod_file_count += 1;
            }
        }
        if mod_file_count > 0 && best.as_ref().map_or(true, |(count, _)| mod_file_count > *count) {
            best = Some((mod_file_count, dir.clone()));
        }
        stack.extend(subdirs);
    }
    let best_dir = best.map(|(_, dir)| dir).ok_or("压缩包内未找到 Mod 文件（.pak / .ucas / .utoc）")?;
    groups(&best_dir)?;
    Ok(())
}

fn extract_pak_archive(source: &Path, target: &Path) -> Result<(), String> {
    // ZIP 走本模块的严格通道（大小/数量上限、拒绝特殊条目、防覆盖）；7z/RAR 复用普通游戏导入的解压实现
    let is_zip = source.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false);
    if is_zip { extract_pak_zip(source, target) } else {
        fs::create_dir(target).map_err(|e| format!("创建解压目录失败: {e}"))?;
        crate::import_mod::extract_archive(source, target)
    }
}

#[tauri::command]
pub async fn pak_import(repo: String, active: String, source: String, character: String, name: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || pak_import_blocking(repo, active, source, character, name))
        .await
        .map_err(|e| format!("导入任务异常: {e}"))?
}

/// 在临时目录完成解压/复制与 PAK 文件组校验，再落盘到 Mod 仓库并创建目录联接启用。
pub(crate) fn pak_import_blocking(repo: String, active: String, source: String, character: String, name: String) -> Result<(), String> {
    let (r, a) = roots(&repo, &active)?;
    junction::ensure_ntfs_volume(&a)?;
    let source_meta = fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
    if is_link(&source_meta) { return Err("导入源不支持链接或重解析点".into()); }
    let source = fs::canonicalize(source).map_err(|e| e.to_string())?;
    if source.starts_with(&r) || source.starts_with(&a) || r.starts_with(&source) || a.starts_with(&source) { return Err("请选择管理目录之外的 Mod 文件夹或压缩包".into()); }
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let is_archive = source.is_file() && ["zip", "7z", "rar"].contains(&ext.as_str());
    // 与加载器一致：也允许直接导入单个 .pak / .ucas / .utoc 文件（连同同目录同名同组的兄弟文件）
    let is_mod_file = source.is_file() && ["pak", "ucas", "utoc"].contains(&ext.as_str());
    if !source.is_dir() && !is_archive && !is_mod_file { return Err("仅支持已解压的 Mod 文件夹、zip / 7z / rar 压缩包，或 .pak 文件".into()); }
    if !is_archive && !is_mod_file { groups(&source)?; }
    {
        let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
        let target = safe_child(&r, &character, &name)?;
        let link = safe_child(&a, &character, &name)?;
        if fs::symlink_metadata(&target).is_ok() { return Err("Mod 仓库中已存在同名 Mod，未覆盖".into()); }
        if fs::symlink_metadata(&link).is_ok() { return Err("游戏生效目录中已存在同名项，请先处理冲突".into()); }
    }
    let staging = tempfile::Builder::new().prefix("emm-pak-import-").tempdir().map_err(|e| format!("创建临时目录失败: {e}"))?;
    let copied = staging.path().join("content");
    if is_archive {
        extract_pak_archive(&source, &copied)?;
        crate::import_mod::clean_junk(&copied);
        validate_pak_tree(&copied)?;
    } else if is_mod_file {
        // 单个 Mod 文件：把同目录下同名的 pak/ucas/utoc 兄弟文件一起打包成一个 Mod
        fs::create_dir(&copied).map_err(|e| e.to_string())?;
        let parent = source.parent().ok_or("无法定位文件所在目录")?;
        let stem = source.file_stem().and_then(|s| s.to_str()).ok_or("文件名不是有效文本")?.to_lowercase();
        for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let p = entry.path();
            let meta = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
            if is_link(&meta) || !meta.is_file() { continue; }
            let e_ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !["pak", "ucas", "utoc"].contains(&e_ext.as_str()) { continue; }
            let e_stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            if e_stem != stem { continue; }
            fs::copy(&p, copied.join(entry.file_name())).map_err(|e| format!("复制失败: {e}"))?;
        }
    } else {
        copy_tree(&source, &copied)?;
        crate::import_mod::clean_junk(&copied);
    }
    groups(&copied)?;

    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(&repo, &active)?;
    let target = safe_child(&r, &character, &name)?;
    let link = safe_child(&a, &character, &name)?;
    if fs::symlink_metadata(&target).is_ok() { return Err("目标已存在，未覆盖".into()); }
    if fs::symlink_metadata(&link).is_ok() { return Err("游戏生效目录存在同名冲突，未导入".into()); }
    let parent = target.parent().ok_or("无效目标目录")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    match fs::rename(&copied, &target) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => move_cross_volume(&copied, &target)?,
        Err(e) => return Err(format!("完成导入失败: {e}")),
    }
    if let Err(err) = junction::create_junction(&link, &target) {
        cleanup_empty_active_char_dir(&a, &character);
        return Err(format!("Mod 已导入仓库，但创建启用联接失败；为保护数据，已保留仓库文件 {}：{err}", target.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_cover_uses_active_root_only() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("active"); let b = tmp.path().join("disabled");
        fs::create_dir(&a)?; fs::create_dir(&b)?;
        let image = tmp.path().join("image.png"); fs::write(&image, b"test image")?;
        let repo = b.to_string_lossy().into_owned();
        pak_set_character_cover(repo.clone(), "role".into(), image.to_string_lossy().into_owned())?;
        assert_eq!(fs::read(b.join("role/_cover.png"))?, b"test image");
        assert!(!a.join("role").exists());
        assert_eq!(pak_character_covers(repo)?.get("role").map(String::as_str), Some("_cover.png"));
        Ok(())
    }

    #[test]
    fn defaults_preserve_existing_covers_and_disabled_characters() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active"); let disabled = tmp.path().join("disabled"); let source = tmp.path().join("source");
        for path in [&active, &disabled, &source] { fs::create_dir(path)?; }
        fs::create_dir(source.join("new"))?; fs::write(source.join("new/_cover.webp"), b"default")?;
        fs::create_dir(source.join("existing"))?; fs::write(source.join("existing/_cover.webp"), b"default")?;
        fs::create_dir(source.join("disabled"))?; fs::write(source.join("disabled/_cover.webp"), b"default")?;
        fs::write(source.join("manifest.json"), r#"[{"name":"new","cover":"_cover.webp"},{"name":"existing","cover":"_cover.webp"},{"name":"disabled","cover":"_cover.webp"}]"#)?;
        fs::create_dir(active.join("existing"))?; fs::write(active.join("existing/_cover.jpg"), b"user")?;
        fs::create_dir(disabled.join("disabled"))?;
        initialize_default_characters(&active, &source)?;
        assert_eq!(fs::read(active.join("new/_cover.webp"))?, b"default");
        assert_eq!(fs::read(active.join("existing/_cover.jpg"))?, b"user");
        assert!(!active.join("existing/_cover.webp").exists());
        assert!(active.join("disabled").exists());
        for (name, expected) in [("png", "_cover.png"), ("webp", "_cover.webp"), ("jpg", "_cover.jpg")] {
            let folder = tmp.path().join(name); fs::create_dir(&folder)?; fs::write(folder.join(expected), b"image")?;
            assert_eq!(character_cover_name(&folder).as_deref(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn character_folders_include_empty_and_disabled_without_duplicates() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let disabled = tmp.path().join("disabled");
        fs::create_dir_all(active.join("共同"))?;
        fs::create_dir_all(disabled.join("共同"))?;
        fs::create_dir_all(disabled.join("停用角色"))?;
        fs::write(active.join("not-a-folder"), "x")?;
        let a = active.to_string_lossy().into_owned();
        let b = disabled.to_string_lossy().into_owned();
        let names = pak_list_characters(b.clone())?;
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"共同".to_string()));
        assert!(names.contains(&"停用角色".to_string()));
        pak_add_character(b.clone(), "新角色".into())?;
        assert!(disabled.join("新角色").is_dir());
        assert!(pak_add_character(b, "停用角色".into()).is_err());
        Ok(())
    }

    #[test]
    fn character_config_key_conflicts_never_overwrite() -> Result<(), String> {
        let mut map = std::collections::HashMap::from([("old/mod".to_string(), 1), ("new/mod".to_string(), 2)]);
        assert!(rename_keys(&mut map, "old", "new").is_err());
        assert_eq!(map.get("old/mod"), Some(&1));
        assert_eq!(map.get("new/mod"), Some(&2));
        map.remove("new/mod");
        rename_keys(&mut map, "old", "new")?;
        assert_eq!(map.get("new/mod"), Some(&1));
        Ok(())
    }

    #[test]
    fn preset_restores_recorded_entries_and_stops_on_conflict() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("active");
        let b = tmp.path().join("disabled");
        for (root, name) in [(&b, "move"), (&a, "conflict"), (&b, "conflict"), (&b, "later"), (&a, "unlisted")] {
            let path = root.join("role").join(name);
            fs::create_dir_all(&path)?;
            for ext in ["pak", "ucas", "utoc"] { fs::write(path.join(format!("mod.{ext}")), b"content")?; }
        }
        let entry = |name: &str| crate::config::PakPresetEntry { character: "role".into(), name: name.into(), enabled: true };
        let entries = [entry("missing"), entry("move"), entry("conflict"), entry("later")];
        let a_root = fs::canonicalize(&a)?;
        let b_root = fs::canonicalize(&b)?;
        let check = check_pak_entries(&b_root, &a_root, &entries)?;
        assert_eq!(check.missing, vec!["role/missing"]);
        assert_eq!(check.conflicts, vec!["role/conflict"]);
        let result = apply_pak_entries(&b_root, &a_root, &entries, &[]);
        assert_eq!(result.moved, 1);
        assert_eq!(result.missing, vec!["role/missing"]);
        assert!(result.error.as_deref().is_some_and(|e| e.contains("conflict")));
        assert!(a.join("role/move").is_dir());
        assert!(b.join("role/later").is_dir());
        assert!(a.join("role/unlisted").is_dir());
        let confirmed = apply_pak_entries(&b_root, &a_root, &entries, &check.conflicts);
        assert!(confirmed.error.is_none());
        assert_eq!(confirmed.moved, 1);
        assert!(a.join("role/later").is_dir());
        assert!(a.join("role/conflict").is_dir() && b.join("role/conflict").is_dir());
        Ok(())
    }

    #[test]
    fn preset_stops_on_invalid_mod_without_moving_later_entries() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("active");
        let b = tmp.path().join("disabled");
        fs::create_dir_all(b.join("role/broken"))?;
        fs::create_dir_all(b.join("role/later"))?;
        fs::create_dir_all(&a)?;
        let entry = |name: &str| crate::config::PakPresetEntry { character: "role".into(), name: name.into(), enabled: true };
        let result = apply_pak_entries(&fs::canonicalize(&b)?, &fs::canonicalize(&a)?, &[entry("broken"), entry("later")], &[]);
        assert_eq!(result.moved, 0);
        assert!(result.error.is_some());
        assert!(b.join("role/later").is_dir());
        assert!(!a.join("role/later").exists());
        Ok(())
    }
    #[test]
    fn unmanaged_pak_detection_ignores_non_pak_files() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path().join("role/mod");
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("readme.txt"), b"text")?;
        assert!(!has_unmanaged_pak(tmp.path())?);
        fs::write(folder.join("test.PAK"), b"pak")?;
        assert!(has_unmanaged_pak(tmp.path())?);
        Ok(())
    }
    #[test]
    fn migration_lists_directories_without_pak() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(active.join("role/empty"))?;
        fs::create_dir_all(&repo)?;
        fs::write(active.join("root.pak"), b"untouched")?;
        let entries = pak_list_unmanaged_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "empty");
        assert_eq!(fs::read(active.join("root.pak"))?, b"untouched");
        Ok(())
    }
    #[test]
    fn migration_includes_empty_character_directories() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(active.join("empty"))?;
        fs::create_dir_all(active.join("existing"))?;
        fs::create_dir_all(repo.join("existing"))?;
        fs::write(active.join("root.pak"), b"unchanged")?;
        let entries = pak_list_unmanaged_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].character, "empty");
        assert!(entries[0].name.is_empty());
        let result = pak_migrate_legacy_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert_eq!(result.migrated, vec!["empty/"]);
        assert!(repo.join("empty").is_dir());
        assert!(active.join("empty").is_dir());
        assert_eq!(fs::read(active.join("root.pak"))?, b"unchanged");
        assert!(pak_list_unmanaged_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?.is_empty());
        Ok(())
    }
    #[test]
    fn migration_copies_role_cover_without_mods() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(active.join("role"))?;
        fs::create_dir_all(&repo)?;
        fs::write(active.join("role/cover.png"), b"image")?;
        let entries = pak_list_unmanaged_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert!(entries.iter().any(|e| e.character == "role" && e.name.is_empty()));
        let result = pak_migrate_legacy_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert_eq!(result.migrated, vec!["role/"]);
        assert_eq!(fs::read(repo.join("role/cover.png"))?, b"image");
        assert_eq!(fs::read(active.join("role/cover.png"))?, b"image");
        Ok(())
    }
    #[test]
    fn merge_overwrites_conflicting_file_and_preserves_backups() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("paks/mod/role/name");
        let target = tmp.path().join("repo/role/name");
        fs::create_dir_all(source.join("nested"))?;
        fs::create_dir_all(target.join("nested"))?;
        fs::write(source.join("nested/same.pak"), b"original")?;
        fs::write(target.join("nested/same.pak"), b"existing")?;
        fs::write(source.join("nested/extra.txt"), b"extra")?;
        merge_existing_mod(&source, &target, &tmp.path().join("repo"), &tmp.path().join("paks/mod"))?;
        assert_eq!(fs::read(target.join("nested/same.pak"))?, b"original");
        assert_eq!(fs::read(target.join("nested/extra.txt"))?, b"extra");
        assert_eq!(fs::read(source.join("nested/same.pak"))?, b"original");
        let backups: Vec<_> = fs::read_dir(tmp.path())?.filter_map(Result::ok).collect();
        assert!(backups.iter().any(|entry| entry.file_name().to_string_lossy().starts_with(".pak-repo-backup-") && fs::read(entry.path().join("original/nested/same.pak")).ok().as_deref() == Some(b"existing")));
        assert!(!backups.iter().any(|entry| entry.file_name().to_string_lossy().starts_with(".pak-legacy-backup-")));
        Ok(())
    }
    #[test]
    fn migration_preserves_backup_and_skips_conflicts() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repo");
        let active = tmp.path().join("paks/active");
        for name in ["migrate", "conflict"] {
            let dir = active.join("role").join(name);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("mod.pak"), name.as_bytes())?;
        }
        fs::create_dir_all(repo.join("role/conflict"))?;
        fs::write(repo.join("role/conflict/keep"), b"keep")?;
        let result = pak_migrate_legacy_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert_eq!(result.migrated.len(), 2);
        assert!(result.skipped.is_empty());
        assert_eq!(fs::read(active.join("role/migrate/mod.pak"))?, b"migrate");
        assert_eq!(fs::read(repo.join("role/migrate/mod.pak"))?, b"migrate");
        assert_eq!(fs::read(active.join("role/conflict/mod.pak"))?, b"conflict");
        assert_eq!(fs::read(repo.join("role/conflict/keep"))?, b"keep");
        let backups: Vec<_> = fs::read_dir(tmp.path())?.filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".pak-legacy-backup-"))
            .collect();
        assert!(backups.is_empty());
        let again = pak_migrate_legacy_blocking(&repo.to_string_lossy(), &active.to_string_lossy())?;
        assert!(again.migrated.is_empty());
        Ok(())
    }
    #[test]
    fn preset_enables_multiple_entries_when_active_root_is_missing() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repo");
        let active = fs::canonicalize(tmp.path())?.join("active");
        for name in ["first", "second"] {
            let dir = repo.join("role").join(name);
            fs::create_dir_all(&dir)?;
            for ext in ["pak", "ucas", "utoc"] { fs::write(dir.join(format!("mod.{ext}")), b"content")?; }
        }
        let entries: Vec<_> = ["first", "second"].iter().map(|name| crate::config::PakPresetEntry { character: "role".into(), name: (*name).into(), enabled: true }).collect();
        let result = apply_pak_entries(&fs::canonicalize(&repo)?, &active, &entries, &[]);
        assert!(result.error.is_none(), "{:?}", result.error);
        assert_eq!(result.moved, 2);
        for name in ["first", "second"] {
            assert!(repo.join("role").join(name).join("mod.pak").exists());
            assert!(active.join("role").join(name).join("mod.pak").exists());
        }
        Ok(())
    }
    #[test]
    fn external_archive_format_smoke_test() -> Result<(), Box<dyn std::error::Error>> {
        let Ok(base) = std::env::var("PAK_FORMAT_TEST_DIR") else { return Ok(()); };
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let disabled = tmp.path().join("disabled");
        fs::create_dir(&active)?;
        fs::create_dir(&disabled)?;
        for ext in ["zip", "7z"] {
            let archive = Path::new(&base).join(format!("sample.{ext}"));
            pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), archive.to_string_lossy().into_owned(), "角色".into(), ext.into())?;
            for part in ["pak", "ucas", "utoc"] {
                assert_eq!(fs::read(active.join(format!("角色/{ext}/wrapper/test.{part}")))?, format!("sample-{part}").as_bytes());
            }
        }
        if let Ok(rar) = std::env::var("PAK_FORMAT_TEST_RAR") {
            let extracted = tmp.path().join("rar-extracted");
            extract_pak_archive(Path::new(&rar), &extracted)?;
            assert_eq!(fs::read(extracted.join(".gitignore"))?, b"target\nCargo.lock\n");
            assert!(pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), rar, "角色".into(), "rar".into()).is_err());
            assert!(!active.join("角色/rar").exists());
        }
        Ok(())
    }
    #[test]
    fn pak_archive_import_peels_wrappers() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active"); let disabled = tmp.path().join("disabled");
        fs::create_dir(&active)?; fs::create_dir(&disabled)?;
        let archive = tmp.path().join("mod.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive)?);
        for ext in ["pak", "ucas", "utoc"] {
            writer.start_file(format!("wrapper/inner/test.{ext}"), zip::write::SimpleFileOptions::default())?;
            writer.write_all(b"test")?;
        }
        writer.finish()?;
        pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), archive.to_string_lossy().into_owned(), "角色".into(), "模组".into())?;
        assert!(active.join("角色/模组/wrapper/inner/test.pak").exists(), "嵌套结构应原样保留");        // 无 PAK 的压缩包应被拒绝
        let empty = tmp.path().join("empty.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&empty)?);
        writer.start_file("readme.txt", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"nothing")?;
        writer.finish()?;
        assert!(pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), empty.to_string_lossy().into_owned(), "角色".into(), "其他".into()).is_err());
        Ok(())
    }
    #[test]
    fn cross_volume_copy_preserves_content_and_conflicts() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        let dst = tmp.path().join("target");
        fs::create_dir_all(src.join("nested"))?;
        for ext in ["pak", "ucas", "utoc"] { fs::write(src.join(format!("nested/test.{ext}")), format!("content-{ext}"))?; }
        fs::write(src.join("preview.png"), b"preview")?;
        fs::create_dir(&dst)?;
        fs::write(dst.join("keep"), b"existing")?;
        assert!(move_cross_volume(&src, &dst).is_err());
        assert_eq!(fs::read(dst.join("keep"))?, b"existing");
        assert!(src.join("nested/test.pak").exists());
        let copied = tmp.path().join("copied");
        copy_tree(&src, &copied)?;
        verify_copied_tree(&src, &copied)?;
        fs::write(copied.join("preview.png"), b"different")?;
        assert!(verify_copied_tree(&src, &copied).is_err());
        assert!(src.join("nested/test.pak").exists());
        let destination = tmp.path().join("success");
        move_cross_volume(&src, &destination)?;
        assert!(!src.exists());
        assert_eq!(fs::read(destination.join("nested/test.pak"))?, b"content-pak");
        assert_eq!(fs::read(destination.join("preview.png"))?, b"preview");
        Ok(())
    }
    #[test]
    fn market_cover_is_detected_and_preserves_existing_image() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let disabled = tmp.path().join("disabled");
        let dir = active.join("角色/模组");
        fs::create_dir_all(&dir)?;
        fs::create_dir(&disabled)?;
        for ext in ["pak", "ucas", "utoc"] { fs::write(dir.join(format!("test.{ext}")), b"test")?; }
        let a = active.to_string_lossy().into_owned();
        let b = disabled.to_string_lossy().into_owned();
        save_market_cover(&a, "角色", "模组", b"cover", "jpg")?;
        assert_eq!(pak_scan_blocking(a.clone(), b.clone())?[0].cover, "_cover.jpg");
        fs::create_dir(dir.join("nested"))?;
        fs::write(dir.join("nested/preview.png"), b"existing")?;
        save_market_cover(&a, "角色", "模组", b"replacement", "jpg")?;
        assert_eq!(fs::read(dir.join("_cover.jpg"))?, b"cover");
        assert_eq!(pak_scan_blocking(a, b)?[0].cover, "nested/preview.png");
        Ok(())
    }
    #[test]
    fn cover_save_scan_replace_toggle_and_conflict() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active");
        let disabled = tmp.path().join("disabled");
        fs::create_dir_all(active.join("角色/模组"))?;
        fs::create_dir(&disabled)?;
        for ext in ["pak", "ucas", "utoc"] { fs::write(active.join(format!("角色/模组/test.{ext}")), b"test")?; }
        fs::write(active.join("角色/模组/preview.jpg"), b"old")?;
        fs::create_dir(active.join("角色/模组/内层"))?;
        fs::write(active.join("角色/模组/内层/preview.png"), b"nested")?;
        let a = active.to_string_lossy().into_owned();
        let d = disabled.to_string_lossy().into_owned();
        let save = |_enabled, data: &str| pak_save_cover(a.clone(), "角色".into(), "模组".into(), data.into());
        assert_eq!(pak_scan_blocking(a.clone(), d.clone())?[0].cover, "内层/preview.png");
        assert!(save(true, "bm90IGFuIGltYWdl").is_err());
        save(true, "iVBORw0KGgo=")?;
        save(true, "iVBORw0KGgoBAg==")?;
        assert_eq!(fs::read(active.join("角色/模组/preview.png"))?, b"\x89PNG\r\n\x1a\n\x01\x02");
        assert_eq!(pak_scan_blocking(a.clone(), d.clone())?[0].cover, "preview.png");
        pak_toggle(a.clone(), d.clone(), "角色".into(), "模组".into(), false)?;
        let entry = pak_scan_blocking(a.clone(), d.clone())?.remove(0);
        assert!(!entry.enabled);
        assert_eq!(entry.cover, "preview.png");
        save(false, "iVBORw0KGgo=")?;
        fs::create_dir_all(active.join("角色/模组"))?;
        save(false, "iVBORw0KGgoBAg==")?;
        assert_eq!(fs::read(active.join("角色/模组/preview.png"))?, b"\x89PNG\r\n\x1a\n\x01\x02");
        Ok(())
    }
    #[test]
    fn guess_matches_chinese_english_and_pinyin() {
        eprintln!("pinyin debug: {:?}", make_pinyin("薄荷"));
        let candidates = vec!["Mint".to_string(), "Iroi".to_string(), "薄荷".to_string(), "自定义角色A".to_string()];
        assert_eq!(guess_character(&candidates, "Mint_Dress"), "Mint");
        assert_eq!(guess_character(&candidates, "Iroi_Skin"), "Iroi");
        assert_eq!(guess_character(&candidates, "baohe_skin"), "薄荷");
        assert_eq!(guess_character(&candidates, "MyMod_自定义角色A"), "自定义角色A");
        assert_eq!(guess_character(&candidates, "Unknown"), "");
        let initials = vec!["女主".to_string()];
        assert_eq!(guess_character(&initials, "nz_Casual"), "女主");
        assert_eq!(guess_character(&initials, "hello"), "");
    }
    #[test]
    fn delete_rejects_conflict_and_invalid_paths() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("active"); let b = tmp.path().join("disabled");
        fs::create_dir_all(a.join("角色/模组"))?; fs::create_dir_all(b.join("角色/模组"))?;
        fs::write(a.join("角色/模组/keep"), b"keep")?;
        let active = a.to_string_lossy().into_owned(); let disabled = b.to_string_lossy().into_owned();
        assert!(pak_delete(active.clone(), disabled.clone(), "角色".into(), "模组".into()).is_err());
        assert!(pak_delete(active.clone(), disabled, "../角色".into(), "模组".into()).is_err());
        assert!(a.join("角色/模组/keep").exists());
        assert!(b.join("角色/模组").exists());
        Ok(())
    }
    #[test]
    fn zip_import_and_reject_unsafe_entries() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active"); let disabled = tmp.path().join("disabled");
        fs::create_dir(&active)?; fs::create_dir(&disabled)?;
        let archive = tmp.path().join("mod.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive)?);
        for ext in ["pak", "ucas", "utoc"] { writer.start_file(format!("nested/test.{ext}"), zip::write::SimpleFileOptions::default())?; writer.write_all(b"test")?; }
        writer.finish()?;
        pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), archive.to_string_lossy().into_owned(), "角色".into(), "Mod".into())?;
        assert!(active.join("角色/Mod/nested/test.pak").exists());
        let bad = tmp.path().join("bad.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&bad)?);
        writer.start_file("../escape.pak", zip::write::SimpleFileOptions::default())?; writer.write_all(b"test")?; writer.finish()?;
        assert!(pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), bad.to_string_lossy().into_owned(), "角色".into(), "坏包".into()).is_err());
        assert!(!tmp.path().join("escape.pak").exists());
        Ok(())
    }
    #[test]
    fn single_pak_legacy_mod_imports() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active"); let disabled = tmp.path().join("disabled");
        fs::create_dir(&active)?; fs::create_dir(&disabled)?;
        let archive = tmp.path().join("legacy.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive)?);
        writer.start_file("Legacy_P.pak", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"legacy-pak")?;
        // macOS 打包附带的元数据文件不应被当成额外 PAK 文件组或留在仓库中
        writer.start_file("__MACOSX/._Legacy_P.pak", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"junk")?;
        writer.start_file("__MACOSX/._Legacy_P.utoc", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"junk")?;
        writer.start_file(".DS_Store", zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"junk")?;
        writer.finish()?;
        pak_import_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned(), archive.to_string_lossy().into_owned(), "角色".into(), "单文件".into())?;
        assert!(active.join("角色/单文件/Legacy_P.pak").exists());
        assert!(!active.join("角色/单文件/__MACOSX").exists(), "系统垃圾目录应被清理");
        assert!(!active.join("角色/单文件/.DS_Store").exists(), "系统垃圾文件应被清理");
        let entries = pak_scan_blocking(active.to_string_lossy().into_owned(), disabled.to_string_lossy().into_owned())?;
        assert!(entries.iter().any(|e| e.name == "单文件" && e.error.is_none() && e.groups == 1 && e.warning.is_none() && e.enabled), "entries: {}", entries.len());
        Ok(())
    }
    #[test]
    fn import_toggle_and_reject_conflicts() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let active = tmp.path().join("active"); let disabled = tmp.path().join("disabled"); let source = tmp.path().join("source");
        fs::create_dir(&active)?; fs::create_dir(&disabled)?; fs::create_dir(&source)?;
        for ext in ["pak", "ucas", "utoc"] { fs::write(source.join(format!("test.{ext}")), ext)?; }
        let a = active.to_string_lossy().to_string(); let d = disabled.to_string_lossy().to_string(); let s = source.to_string_lossy().to_string();
        pak_import_blocking(a.clone(), d.clone(), s.clone(), "角色".into(), "模组".into())?;
        assert_eq!(pak_scan_blocking(a.clone(), d.clone())?.len(), 1);
        assert!(pak_import_blocking(a.clone(), d.clone(), s, "角色".into(), "模组".into()).is_err());
        pak_toggle(a.clone(), d.clone(), "角色".into(), "模组".into(), false)?;
        assert!(active.join("角色/模组/test.pak").exists());
        assert!(!disabled.join("角色/模组").exists());
        pak_toggle(a, d, "角色".into(), "模组".into(), true)?;
        assert!(disabled.join("角色/模组/test.pak").exists());
        Ok(())
    }
    #[test]
    fn derives_active_path_without_creating_it() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let paks = tmp.path().join("Client/WindowsNoEditor/HT/Content/Paks");
        fs::create_dir_all(&paks)?;
        assert!(pak_active_path(tmp.path().to_string_lossy().into_owned()).is_ok());
        let exe = tmp.path().join("NTEGlobalLauncher.exe"); fs::write(&exe, "test")?;
        let derived = pak_active_path(tmp.path().to_string_lossy().into_owned())?;
        assert_eq!(PathBuf::from(derived), fs::canonicalize(&paks)?.join("MOD"));
        assert!(!paks.join("MOD").exists());
        fs::remove_file(&exe)?;
        fs::write(tmp.path().join("NTELAUNCHER.EXE"), "test")?;
        assert!(pak_active_path(tmp.path().to_string_lossy().into_owned()).is_ok());
        assert!(pak_active_path(tmp.path().join("NTELAUNCHER.EXE").to_string_lossy().into_owned()).is_err());
        fs::remove_dir_all(&paks)?;
        assert!(pak_active_path(tmp.path().to_string_lossy().into_owned()).is_err());
        Ok(())
    }
    #[test]
    fn launcher_finds_named_root_from_multiple_levels() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Neverness To Everness");
        fs::create_dir_all(root.join("Client/WindowsNoEditor/HT/Content/Paks"))?;
        let launcher = root.join("NTEGlobalLauncher.exe");
        fs::write(&launcher, "test")?;
        assert_eq!(PathBuf::from(pak_root_from_launcher(launcher.to_string_lossy().into_owned())?), root);
        let nested = root.join("launcher/bin");
        fs::create_dir_all(&nested)?;
        let cn_launcher = nested.join("NTELAUNCHER.EXE");
        fs::write(&cn_launcher, "test")?;
        assert_eq!(PathBuf::from(pak_root_from_launcher(cn_launcher.to_string_lossy().into_owned())?), root);
        let bad = nested.join("game.exe"); fs::write(&bad, "test")?;
        assert!(pak_root_from_launcher(bad.to_string_lossy().into_owned()).is_err());
        assert!(pak_root_from_launcher(nested.join("MissingLauncher.exe").to_string_lossy().into_owned()).is_err());
        let outside = tmp.path().join("Launcher.exe"); fs::write(&outside, "test")?;
        assert!(pak_root_from_launcher(outside.to_string_lossy().into_owned()).is_err());
        let no_paks = tmp.path().join("other/Neverness To Everness"); fs::create_dir_all(&no_paks)?;
        let invalid = no_paks.join("Launcher.exe"); fs::write(&invalid, "test")?;
        assert!(pak_root_from_launcher(invalid.to_string_lossy().into_owned()).is_err());
        Ok(())
    }
    #[test]
    fn scan_reports_conflicts_and_incomplete_mods() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("active"); let b = tmp.path().join("disabled");
        for root in [&a, &b] {
            let folder = root.join("角色").join("重复"); fs::create_dir_all(&folder)?;
            for ext in ["pak", "ucas", "utoc"] { fs::write(folder.join(format!("test.{ext}")), ext)?; }
        }
        let incomplete = a.join("角色").join("无Pak"); fs::create_dir_all(&incomplete)?;
        fs::write(incomplete.join("readme.txt"), "x")?;
        let partial = a.join("角色").join("部分三件套"); fs::create_dir_all(&partial)?;
        fs::write(partial.join("test.pak"), "x")?; fs::write(partial.join("test.ucas"), "x")?;
        let legacy = a.join("角色").join("单Pak"); fs::create_dir_all(&legacy)?; fs::write(legacy.join("legacy_P.pak"), "x")?;
        let no_pak = a.join("角色").join("仅IoStore"); fs::create_dir_all(&no_pak)?;
        fs::write(no_pak.join("test.ucas"), "x")?; fs::write(no_pak.join("test.utoc"), "x")?;
        let entries = pak_scan_blocking(a.to_string_lossy().to_string(), b.to_string_lossy().to_string())?;
        assert_eq!(entries.iter().filter(|e| e.conflict).count(), 1);
        let get = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
        assert!(get("无Pak").error.is_some());
        assert!(get("部分三件套").error.is_none() && get("部分三件套").groups == 1);
        assert!(get("部分三件套").warning.as_deref().is_some_and(|w| w.contains(".utoc")), "缺 utoc 应给出非阻断提示");
        assert!(get("单Pak").error.is_none() && get("单Pak").groups == 1 && get("单Pak").warning.is_none());
        assert!(get("仅IoStore").error.is_none() && get("仅IoStore").groups == 1);
        assert!(get("仅IoStore").warning.as_deref().is_some_and(|w| w.contains(".pak")), "缺 pak 应给出非阻断提示");
        assert!(entries.iter().all(|e| !e.conflict || e.name == "重复"));
        Ok(())
    }
    #[test]
    fn accepts_mod_files_and_rejects_non_mod_dirs() -> Result<(), Box<dyn std::error::Error>> {
        // 与加载器一致：只要存在 .pak / .ucas / .utoc 任一文件即可管理，不强制三件套
        let single = tempfile::tempdir()?; fs::write(single.path().join("test.pak"), "data")?;
        assert_eq!(groups(single.path()).unwrap(), 1, "单个 .pak 合法");
        let partial = tempfile::tempdir()?;
        fs::write(partial.path().join("test.pak"), "data")?; fs::write(partial.path().join("test.ucas"), "data")?;
        assert_eq!(groups(partial.path()).unwrap(), 1, "部分 IoStore 文件组也允许管理");
        let orphan = tempfile::tempdir()?; fs::write(orphan.path().join("test.utoc"), "data")?;
        assert_eq!(groups(orphan.path()).unwrap(), 1, "单独的 .utoc 也允许管理");
        let empty = tempfile::tempdir()?;
        assert!(groups(empty.path()).is_err());
        let no_pak = tempfile::tempdir()?; fs::write(no_pak.path().join("readme.txt"), "data")?;
        assert!(groups(no_pak.path()).is_err(), "没有 Mod 文件的目录应报错");
        assert!(segment("../bad").is_err()); assert!(segment("C:bad").is_err());
        Ok(())
    }
    #[test]
    fn loose_pak_file_import_bundles_sibling_files() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repo"); let active = tmp.path().join("active"); let downloads = tmp.path().join("downloads");
        fs::create_dir(&repo)?; fs::create_dir(&active)?; fs::create_dir(&downloads)?;
        for ext in ["pak", "ucas", "utoc"] { fs::write(downloads.join(format!("skin_P.{ext}")), ext)?; }
        fs::write(downloads.join("other.pak"), "other")?;
        pak_import_blocking(
            repo.to_string_lossy().into_owned(),
            active.to_string_lossy().into_owned(),
            downloads.join("skin_P.pak").to_string_lossy().into_owned(),
            "角色".into(), "肤色包".into(),
        )?;
        let mod_dir = repo.join("角色").join("肤色包");
        for ext in ["pak", "ucas", "utoc"] { assert!(mod_dir.join(format!("skin_P.{ext}")).exists(), "应带上同名 {ext} 兄弟文件"); }
        assert!(!mod_dir.join("other.pak").exists(), "不应带上其它 Mod 的文件");
        let entries = pak_scan_blocking(repo.to_string_lossy().into_owned(), active.to_string_lossy().into_owned())?;
        assert!(entries.iter().any(|e| e.name == "肤色包" && e.error.is_none() && e.groups == 1 && e.enabled), "entries: {}", entries.len());
        Ok(())
    }
}

/// 检查异环 Mod 在仓库目录中存在且为普通目录。
pub fn validate_pak_entry(repo: &str, character: &str, name: &str) -> Result<(), String> {
    let _guard = PAK_LOCK.lock().map_err(|e| format!("管理锁不可用: {e}"))?;
    let r = repo_only(repo)?;
    let target = safe_child(&r, character, name)?;
    let meta = fs::symlink_metadata(target).map_err(|e| format!("读取 Mod 目录失败: {e}"))?;
    if !meta.is_dir() || is_link(&meta) { return Err("Mod 不是普通目录".into()); }
    Ok(())
}

/// 保存异环 Mod 预览图到 Mod 仓库目录。
#[tauri::command]
pub fn pak_save_cover(repo: String, character: String, name: String, base64_data: String) -> Result<(), String> {
    use std::io::Write;
    const MAX_BYTES: usize = 20 * 1024 * 1024;
    if base64_data.len() > MAX_BYTES.div_ceil(3) * 4 { return Err("图片超过 20 MiB".into()); }
    let bytes = crate::base64_decode(&base64_data)?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES { return Err("图片为空或超过 20 MiB".into()); }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") { return Err("预览图必须是 PNG 格式".into()); }
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    let dir = safe_child(&r, &character, &name)?;
    let meta = fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
    if !meta.is_dir() || is_link(&meta) { return Err("Mod 不是普通目录".into()); }
    let target = dir.join("preview.png");
    match fs::symlink_metadata(&target) { Ok(m) if is_link(&m) || !m.is_file() => return Err("预览图目标不是普通文件".into()), Ok(_) => (), Err(e) if e.kind() == std::io::ErrorKind::NotFound => (), Err(e) => return Err(e.to_string()) }
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| format!("写入预览图失败: {e}"))?;
    temp.persist(&target).map_err(|e| format!("保存预览图失败: {e}"))?;
    Ok(())
}

/// 生成拼音全拼与首字母（非汉字字符原样保留小写）。
fn make_pinyin(s: &str) -> (String, String) {
    use pinyin::ToPinyin;
    let mut full = String::new();
    let mut initials = String::new();
    for c in s.chars() {
        if let Some(py) = c.to_pinyin() {
            let plain = py.plain();
            full.push_str(plain);
            if let Some(first) = plain.chars().next() {
                initials.push(first);
            }
        } else if c.is_ascii_alphanumeric() {
            let lower = c.to_ascii_lowercase();
            full.push(lower);
            initials.push(lower);
        }
    }
    (full, initials)
}

/// 依据文件名中的中文、英文或拼音推断角色（未匹配返回空串）。
pub fn guess_character(candidates: &[String], file_stem: &str) -> String {
    let needle = file_stem.to_lowercase();
    let mut scored: Vec<(usize, usize, &String)> = Vec::new();
    for candidate in candidates {
        let lower = candidate.to_lowercase();
        let (full, initials) = make_pinyin(&lower);
        for (rank, key) in [lower.as_str(), full.as_str(), initials.as_str()].into_iter().enumerate() {
            if key.len() >= 2 && needle.contains(key) {
                scored.push((rank, key.len(), candidate));
                break;
            }
        }
    }
    scored.into_iter().min_by_key(|(rank, len, _)| (*rank, std::cmp::Reverse(*len))).map(|(_, _, name)| name.clone()).unwrap_or_default()
}

/// 在文件管理器中打开 Mod 仓库中的 Mod 文件夹。
#[tauri::command]
pub fn pak_open_folder(repo: String, character: String, name: String) -> Result<(), String> {
    validate_pak_entry(&repo, &character, &name)?;
    let r = repo_only(&repo)?;
    let target = safe_child(&r, &character, &name)?;
    tauri_plugin_opener::open_path(&target, None::<&str>).map_err(|e| format!("打开 Mod 文件夹失败: {e}"))
}

/// 在悬浮预览窗中打开 PAK Mod 的预览图（双击详情缩略图查看原图）
#[tauri::command]
pub async fn pak_open_image(app: tauri::AppHandle, repo: String, character: String, name: String, cover: String, title: String) -> Result<(), String> {
    validate_pak_entry(&repo, &character, &name)?;
    let valid_name = std::path::Path::new(&cover)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == cover);
    if !valid_name { return Err("图片文件名无效".into()); }
    let r = repo_only(&repo)?;
    let dir = safe_child(&r, &character, &name)?;
    let canon_dir = fs::canonicalize(&dir).map_err(|e| format!("读取 Mod 目录失败: {e}"))?;
    let image = dir.join(&cover);
    let canon_img = fs::canonicalize(&image).map_err(|e| format!("图片不存在: {e}"))?;
    if !canon_img.starts_with(&canon_dir) || !canon_img.is_file() {
        return Err("图片路径无效".into());
    }
    crate::image_preview::show_preview(&app, &image.to_string_lossy(), &title)
}

/// 删除 Mod：先安全解除生效目录的 NTFS 目录联接，再将仓库目录移入系统回收站。
#[tauri::command]
pub fn pak_delete(repo: String, active: String, character: String, name: String) -> Result<(), String> {
    let _guard = PAK_LOCK.lock().map_err(|e| format!("管理锁不可用: {e}"))?;
    let (r, a) = roots(&repo, &active)?;
    let target = safe_child(&r, &character, &name)?;
    let meta = fs::symlink_metadata(&target).map_err(|e| format!("读取 Mod 目录失败: {e}"))?;
    if is_link(&meta) || !meta.is_dir() { return Err("目标不是普通目录或包含重解析点，未删除".into()); }

    if a.exists() {
        let slot = safe_child(&a, &character, &name)?;
        match junction::inspect_active_slot(&slot, &r)? {
            ActiveSlot::Absent => (),
            ActiveSlot::JunctionToRepo { canonical_target } => {
                let canon_target = fs::canonicalize(&target).map_err(|e| e.to_string())?;
                if canonical_target != canon_target {
                    return Err("生效目录中的联接指向仓库内其他目录，未删除任何文件".into());
                }
                junction::remove_junction(&slot, &r)?;
                cleanup_empty_active_char_dir(&a, &character);
            }
            ActiveSlot::DanglingJunctionToRepo => return Err("生效目录中的联接目标不存在，无法确认归属；未删除任何文件".into()),
            ActiveSlot::RealDir => return Err("游戏生效目录中存在同名实体 Mod，请先迁移或手动处理；未删除任何文件".into()),
            ActiveSlot::ForeignLink(reason) => return Err(format!("生效目录中存在非本管理器创建的链接（{reason}）；未删除任何文件")),
            ActiveSlot::OtherFile => return Err("游戏生效目录中存在同名文件冲突；未删除任何文件".into()),
        }
    }

    trash::delete(&target).map_err(|e| format!("移入回收站失败，未执行永久删除: {e}"))?;
    Ok(())
}

fn verify_copied_tree(source: &Path, target: &Path) -> Result<(), String> {
    use std::io::{BufReader, Read};
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        let meta = fs::symlink_metadata(&source_path).map_err(|e| e.to_string())?;
        if is_link(&meta) { return Err("源目录包含链接或重解析点".into()); }
        if meta.is_dir() {
            verify_copied_tree(&source_path, &target_path)?;
        } else if meta.is_file() {
            let mut a = BufReader::new(fs::File::open(&source_path).map_err(|e| e.to_string())?);
            let mut b = BufReader::new(fs::File::open(&target_path).map_err(|e| e.to_string())?);
            let mut left = [0u8; 65536];
            let mut right = [0u8; 65536];
            loop {
                let n = a.read(&mut left).map_err(|e| e.to_string())?;
                let mut read = 0;
                while read < n {
                    let count = b.read(&mut right[read..n]).map_err(|e| e.to_string())?;
                    if count == 0 { return Err("复制校验失败：目标文件不完整".into()); }
                    read += count;
                }
                if left[..n] != right[..n] { return Err("复制校验失败：文件内容不一致".into()); }
                if n == 0 {
                    if b.read(&mut right[..1]).map_err(|e| e.to_string())? != 0 { return Err("复制校验失败：目标文件大小不一致".into()); }
                    break;
                }
            }
        } else { return Err("不支持特殊文件".into()); }
    }
    Ok(())
}

fn move_cross_volume(src: &Path, dst: &Path) -> Result<(), String> {
    move_cross_volume_dir(src, dst, true)
}

fn move_cross_volume_dir(src: &Path, dst: &Path, verify_pak_groups: bool) -> Result<(), String> {
    let parent = dst.parent().ok_or("无效目标目录")?;
    let staging = tempfile::Builder::new().prefix(".pak-move-").tempdir_in(parent).map_err(|e| format!("创建暂存目录失败: {e}"))?;
    let copied = staging.path().join("content");
    copy_tree(src, &copied)?;
    if verify_pak_groups { groups(&copied)?; }
    verify_copied_tree(src, &copied)?;
    if dst.exists() { return Err("目标目录已存在，未覆盖；源文件保留".into()); }
    fs::rename(&copied, dst).map_err(|e| format!("完成复制失败，源文件保留: {e}"))?;
    if let Err(e) = verify_copied_tree(src, dst).and_then(|()| verify_copied_tree(dst, src)) {
        return Err(format!("目标已复制，但源目录发生变化或校验失败: {e}。未清理源目录，请检查两侧：{} 和 {}", src.display(), dst.display()));
    }
    if let Err(e) = fs::remove_dir_all(src) {
        return Err(format!("目标已完成复制，但清理源目录失败: {e}。目标副本完整，源目录可能部分保留，请检查：{} 和 {}", src.display(), dst.display()));
    }
    Ok(())
}

/// 返回当前游戏的角色重命名映射（旧配置中只有全局的异环映射，作为异环的兜底）。
#[tauri::command]
pub fn pak_character_renames(game_id: String) -> std::collections::HashMap<String, String> {
    let cfg = crate::config::load_config();
    let target = if game_id.trim().is_empty() {
        crate::config::active_game(&cfg).map(|g| g.id.clone()).unwrap_or_default()
    } else {
        game_id
    };
    if let Some(game) = cfg.games.iter().find(|g| g.id == target) {
        if !game.pak_character_renames.is_empty() { return game.pak_character_renames.clone(); }
        if game.id == "neverness" { return cfg.pak_character_renames.clone(); }
    }
    std::collections::HashMap::new()
}

fn character_cover_name(dir: &Path) -> Option<String> {
    ["_cover.png", "_cover.webp", "_cover.jpg"].iter().find_map(|name| {
        let metadata = fs::symlink_metadata(dir.join(name)).ok()?;
        if metadata.is_file() && !is_link(&metadata) { Some((*name).into()) } else { None }
    })
}

#[derive(serde::Deserialize)]
struct DefaultPakCharacter {
    name: String,
    cover: Option<String>,
}

fn initialize_default_characters(repo: &Path, source: &Path) -> Result<(), String> {
    use std::io::Write;
    let manifest = fs::read(source.join("manifest.json")).map_err(|e| format!("读取默认角色清单失败: {e}"))?;
    let characters: Vec<DefaultPakCharacter> = serde_json::from_slice(&manifest).map_err(|e| format!("默认角色清单无效: {e}"))?;
    for item in characters {
        let name = segment(&item.name)?;
        let target = repo.join(name);
        match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => (),
            Ok(_) => return Err(format!("角色路径不是普通目录: {}", target.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&target).map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        }
        if character_cover_name(&target).is_some() { continue; }
        if let Some(cover) = item.cover {
            if !["_cover.png", "_cover.webp", "_cover.jpg"].contains(&cover.as_str()) { return Err("默认角色封面名称无效".into()); }
            let bytes = fs::read(source.join(name).join(&cover)).map_err(|e| format!("读取默认角色封面失败: {e}"))?;
            match fs::OpenOptions::new().write(true).create_new(true).open(target.join(cover)) {
                Ok(mut file) => file.write_all(&bytes).map_err(|e| format!("写入默认封面失败: {e}"))?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(format!("创建默认封面失败: {e}")),
            }
        }
    }
    Ok(())
}

/// 仅异环：首次在 Mod 仓库初始化默认角色；不覆盖用户已有目录或任何封面。
/// 其他 PAK 游戏没有内置默认角色，直接跳过。
#[tauri::command]
pub fn pak_initialize_characters(app: tauri::AppHandle, repo: String) -> Result<(), String> {
    use tauri::Manager;
    let cfg = crate::config::load_config();
    let is_neverness = crate::config::active_game(&cfg).is_some_and(|g| g.id == "neverness");
    if !is_neverness { return Ok(()); }
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    let resources = app.path().resource_dir().map_err(|e| e.to_string())?;
    initialize_default_characters(&r, &resources.join("resources").join("neverness-defaults"))
}

/// 列出 Mod 仓库中已有角色封面及其真实文件名。
#[tauri::command]
pub fn pak_character_covers(repo: String) -> Result<BTreeMap<String, String>, String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    let mut names = BTreeMap::new();
    for entry in fs::read_dir(r).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if meta.is_dir() && !is_link(&meta) {
            if let Some(cover) = character_cover_name(&entry.path()) {
                names.insert(entry.file_name().to_string_lossy().into_owned(), cover);
            }
        }
    }
    Ok(names)
}

/// 将角色封面保存到 Mod 仓库的角色根目录。
#[tauri::command]
pub fn pak_set_character_cover(repo: String, character: String, image_path: String) -> Result<(), String> {
    use std::io::Write;
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let r = repo_only(&repo)?;
    segment(&character)?;
    let dir = r.join(&character);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => (),
        Ok(_) => return Err("角色路径不是普通目录".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&dir).map_err(|e| e.to_string())?,
        Err(e) => return Err(format!("检查角色目录失败: {e}")),
    }
    let bytes = fs::read(image_path).map_err(|e| format!("读取图片失败: {e}"))?;
    if bytes.is_empty() { return Err("图片内容为空".into()); }
    let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    tmp.write_all(&bytes).map_err(|e| e.to_string())?;
    tmp.persist(dir.join("_cover.png")).map_err(|e| format!("保存封面失败: {}", e.error))?;
    Ok(())
}

fn rename_keys<T: Clone>(map: &mut std::collections::HashMap<String, T>, old: &str, new: &str) -> Result<(), String> {
    let prefix = format!("{old}/");
    let updates: Vec<_> = map.iter().filter_map(|(key, value)| key.strip_prefix(&prefix).map(|suffix| (key.clone(), format!("{new}/{suffix}"), value.clone()))).collect();
    if updates.iter().any(|(_, target, _)| map.contains_key(target)) { return Err("新角色名已有相关配置，未覆盖；请先处理冲突".into()); }
    for (old_key, new_key, value) in updates { map.remove(&old_key); map.insert(new_key, value); }
    Ok(())
}

/// 重命名 Mod 仓库中的角色目录，并重建生效目录中对应的 NTFS 目录联接，同步预设与配置关联。
#[tauri::command]
pub fn pak_rename_character(repo: String, active: String, old_name: String, new_name: String) -> Result<(), String> {
    let new_name = new_name.trim();
    segment(&old_name)?; segment(new_name)?;
    if old_name == new_name { return Ok(()); }
    if old_name.to_lowercase() == new_name.to_lowercase() { return Err("暂不支持仅修改大小写的角色重命名".into()); }
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(&repo, &active)?;
    let from = r.join(&old_name);
    let to = r.join(new_name);
    match fs::symlink_metadata(&to) {
        Ok(_) => return Err(format!("目标角色目录已存在：{}", to.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.to_string()),
    }
    match fs::symlink_metadata(&from) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => (),
        Ok(_) => return Err("角色目录不是普通目录".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("角色文件夹不存在，请刷新角色列表".into()),
        Err(e) => return Err(e.to_string()),
    }

    let mut active_mods: Vec<String> = Vec::new();
    let active_old = a.join(&old_name);
    let active_new = a.join(new_name);
    if a.exists() && fs::symlink_metadata(&active_old).is_ok() {
        match fs::symlink_metadata(&active_new) {
            Ok(_) => return Err(format!("游戏生效目录已存在目标角色目录：{}", active_new.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
        let old_char_meta = fs::symlink_metadata(&active_old).map_err(|e| e.to_string())?;
        if is_link(&old_char_meta) || !old_char_meta.is_dir() {
            return Err("生效目录中的旧角色路径不是普通目录".into());
        }
        for entry in fs::read_dir(&active_old).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let mod_name = entry.file_name().to_string_lossy().into_owned();
            match junction::inspect_active_slot(&entry.path(), &r)? {
                ActiveSlot::JunctionToRepo { canonical_target } => {
                    let expected = fs::canonicalize(from.join(&mod_name)).map_err(|e| e.to_string())?;
                    if canonical_target != expected {
                        return Err(format!("生效目录中 {mod_name} 未指向原角色仓库目录"));
                    }
                    active_mods.push(mod_name);
                }
                ActiveSlot::Absent => (),
                ActiveSlot::DanglingJunctionToRepo => return Err(format!("生效目录存在无法确认归属的悬空联接 ({old_name}/{mod_name})，已中止角色重命名")),
                ActiveSlot::RealDir => return Err(format!("生效目录存在未纳管实体 Mod ({old_name}/{mod_name})，请先迁移后再重命名角色")),
                ActiveSlot::ForeignLink(reason) => return Err(format!("生效目录存在外部链接 ({reason})，已中止角色重命名")),
                ActiveSlot::OtherFile => return Err(format!("生效目录存在异常文件 ({old_name}/{mod_name})，已中止角色重命名")),
            }
        }
    }
    if !active_mods.is_empty() {
        junction::ensure_ntfs_volume(&a)?;
    }

    let mut cfg = crate::config::load_config();
    let active_id = crate::config::active_game(&cfg).map(|g| g.id.clone()).ok_or("尚未选择游戏")?;
    let game = cfg.games.iter_mut().find(|g| g.id == active_id).ok_or("当前游戏配置不存在")?;
    if !crate::config::is_pak_game(game) { return Err("当前游戏不是 PAK 类型".into()); }
    // 旧配置只有全局的异环重命名映射：迁移进异环自己的映射（只做一次）
    if active_id == "neverness" && !cfg.pak_character_renames.is_empty() {
        let legacy = std::mem::take(&mut cfg.pak_character_renames);
        for (key, value) in legacy {
            game.pak_character_renames.entry(key).or_insert(value);
        }
    }
    rename_keys(&mut game.mod_sections, &old_name, new_name)?;
    rename_keys(&mut game.mod_notes, &old_name, new_name)?;
    rename_keys(&mut game.market_sources, &old_name, new_name)?;
    for s in &mut game.sections { if s.character == old_name { s.character = new_name.to_string(); } }
    for name in &mut game.character_order { if *name == old_name { *name = new_name.to_string(); } }
    let prefix = format!("{old_name}/");
    for key in &mut game.pinned_mods { if let Some(rest) = key.strip_prefix(&prefix) { *key = format!("{new_name}/{rest}"); } }
    for value in game.pak_character_renames.values_mut() { if *value == old_name { *value = new_name.to_string(); } }
    game.pak_character_renames.insert(old_name.clone(), new_name.to_string());
    game.pak_character_renames.retain(|key, value| key != value);
    for preset in &mut cfg.pak_presets {
        if !preset_belongs(preset, &active_id) { continue; }
        for entry in &mut preset.entries { if entry.character == old_name { entry.character = new_name.to_string(); } }
    }

    for mod_name in &active_mods {
        junction::remove_junction(&active_old.join(mod_name), &r)?;
    }
    if let Err(e) = fs::rename(&from, &to) {
        for mod_name in &active_mods {
            let _ = junction::create_junction(&active_old.join(mod_name), &from.join(mod_name));
        }
        return Err(format!("重命名失败: {e}"));
    }
    if let Err(e) = crate::config::save_config(&cfg) {
        let _ = fs::rename(&to, &from);
        for mod_name in &active_mods {
            let _ = junction::create_junction(&active_old.join(mod_name), &from.join(mod_name));
        }
        return Err(format!("保存关联失败，已回退: {e}"));
    }
    cleanup_empty_active_char_dir(&a, &old_name);
    for mod_name in &active_mods {
        let target_mod = to.join(mod_name);
        if target_mod.is_dir() {
            junction::create_junction(&active_new.join(mod_name), &target_mod)?;
        }
    }
    Ok(())
}

/// 预设是否属于某个游戏；旧配置里的预设没有 game_id，归异环所有。
fn preset_belongs(preset: &crate::config::PakPreset, game_id: &str) -> bool {
    preset.game_id == game_id || (preset.game_id.is_empty() && game_id == "neverness")
}

/// 列出某个 PAK 游戏的预设（与普通游戏的预设分开保存）。
#[tauri::command]
pub fn pak_list_presets(game_id: String) -> Vec<crate::config::PakPreset> {
    crate::config::load_config().pak_presets.into_iter().filter(|preset| preset_belongs(preset, &game_id)).collect()
}

/// 快照 Mod 仓库及启用联接状态；遇到冲突或扫描错误时拒绝保存。
#[tauri::command]
pub fn pak_save_preset(game_id: String, repo: String, active: String, name: String) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() { return Err("预设名称不能为空".into()); }
    let entries = pak_scan_blocking(repo, active)?;
    for entry in &entries {
        if entry.conflict { return Err(format!("存在目录冲突：{}/{}，请处理后再保存", entry.character, entry.name)); }
        if let Some(error) = &entry.error { return Err(format!("无法保存 {}/{}：{}", entry.character, entry.name, error)); }
        segment(&entry.character)?;
        segment(&entry.name)?;
    }
    let mut config = crate::config::load_config();
    // 同名预设只替换当前游戏的；其他游戏的同名预设不受影响
    config.pak_presets.retain(|preset| !(preset.name == name && preset_belongs(preset, &game_id)));
    config.pak_presets.push(crate::config::PakPreset {
        game_id: game_id.clone(),
        name: name.to_string(),
        entries: entries.into_iter().map(|entry| crate::config::PakPresetEntry { character: entry.character, name: entry.name, enabled: entry.enabled }).collect(),
        created_at: crate::preset::chrono_now(),
    });
    crate::config::save_config(&config)
}

/// 删除某个 PAK 游戏的预设，不操作 Mod 文件。
#[tauri::command]
pub fn pak_delete_preset(game_id: String, name: String) -> Result<(), String> {
    let mut config = crate::config::load_config();
    let before = config.pak_presets.len();
    config.pak_presets.retain(|preset| !(preset.name == name && preset_belongs(preset, &game_id)));
    if before == config.pak_presets.len() { return Err(format!("预设不存在：{name}")); }
    crate::config::save_config(&config)
}

/// 异环预设应用结果，失败时保留已处理数量和已发现的缺失项。
#[derive(serde::Serialize)]
pub struct PakPresetResult {
    pub moved: usize,
    pub missing: Vec<String>,
    pub error: Option<String>,
}

#[derive(serde::Serialize)]
pub struct PakPresetCheck {
    pub missing: Vec<String>,
    pub conflicts: Vec<String>,
}

fn check_pak_entries(r: &Path, a: &Path, entries: &[crate::config::PakPresetEntry]) -> Result<PakPresetCheck, String> {
    let mut result = PakPresetCheck { missing: Vec::new(), conflicts: Vec::new() };
    let active_exists = a.exists();
    for entry in entries {
        let label = format!("{}/{}", entry.character, entry.name);
        let repo_mod = safe_child(r, &entry.character, &entry.name)?;
        match fs::symlink_metadata(&repo_mod) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                result.missing.push(label);
                continue;
            }
            Err(e) => return Err(format!("检查 {} 失败: {e}", repo_mod.display())),
            Ok(meta) if !meta.is_dir() || is_link(&meta) => {
                result.conflicts.push(label);
                continue;
            }
            Ok(_) => (),
        }
        if active_exists {
            let slot = safe_child(a, &entry.character, &entry.name)?;
            match junction::inspect_active_slot(&slot, r)? {
                ActiveSlot::Absent => (),
                ActiveSlot::JunctionToRepo { canonical_target } => {
                    let canon_repo_mod = fs::canonicalize(&repo_mod).map_err(|e| e.to_string())?;
                    if canonical_target != canon_repo_mod {
                        result.conflicts.push(label);
                    }
                }
                ActiveSlot::DanglingJunctionToRepo | ActiveSlot::ForeignLink(_) | ActiveSlot::RealDir | ActiveSlot::OtherFile => {
                    result.conflicts.push(label);
                }
            }
        }
    }
    Ok(result)
}

/// 应用前检查预设中缺失和冲突的 Mod，不修改任何文件。
#[tauri::command]
pub fn pak_check_preset(game_id: String, repo: String, active: String, name: String) -> Result<PakPresetCheck, String> {
    let config = crate::config::load_config();
    let preset = config.pak_presets.iter().find(|preset| preset.name == name && preset_belongs(preset, &game_id)).ok_or("预设不存在")?;
    let _guard = PAK_LOCK.lock().map_err(|e| format!("管理锁不可用: {e}"))?;
    let (r, a) = roots(&repo, &active)?;
    check_pak_entries(&r, &a, &preset.entries)
}

fn apply_pak_entries(r: &Path, a: &Path, entries: &[crate::config::PakPresetEntry], skip_conflicts: &[String]) -> PakPresetResult {
    let mut result = PakPresetResult { moved: 0, missing: Vec::new(), error: None };
    for entry in entries {
        let label = format!("{}/{}", entry.character, entry.name);
        if skip_conflicts.contains(&label) { continue; }
        let step = (|| -> Result<bool, String> {
            let repo_mod = safe_child(r, &entry.character, &entry.name)?;
            match fs::symlink_metadata(&repo_mod) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    result.missing.push(label.clone());
                    return Ok(false);
                }
                Err(e) => return Err(format!("检查仓库目录失败: {e}")),
                Ok(meta) if !meta.is_dir() || is_link(&meta) => return Err("仓库 Mod 目录无效或包含重解析点".into()),
                Ok(_) => (),
            }
            let current_enabled = if !a.exists() {
                false
            } else {
                let slot = safe_child(a, &entry.character, &entry.name)?;
                match junction::inspect_active_slot(&slot, r)? {
                    ActiveSlot::Absent => false,
                    ActiveSlot::JunctionToRepo { canonical_target } => {
                        let canon_repo_mod = fs::canonicalize(&repo_mod).map_err(|e| e.to_string())?;
                        if canonical_target != canon_repo_mod {
                            return Err("生效目录中的联接指向仓库内其他目录，请重新检查预设".into());
                        }
                        true
                    }
                    ActiveSlot::RealDir | ActiveSlot::ForeignLink(_) | ActiveSlot::DanglingJunctionToRepo | ActiveSlot::OtherFile => {
                        return Err("出现未确认的生效目录冲突，已中止处理，请重新检查预设".into());
                    }
                }
            };
            if current_enabled == entry.enabled {
                return Ok(false);
            }
            toggle_locked(r, a, &entry.character, &entry.name, entry.enabled)?;
            Ok(true)
        })();
        match step {
            Ok(true) => result.moved += 1,
            Ok(false) => (),
            Err(error) => { result.error = Some(format!("{label}：{error}")); break; }
        }
    }
    result
}

/// 应用预设中记录的 Mod；未记录的 Mod 保持原状。
#[tauri::command]
pub fn pak_apply_preset(game_id: String, repo: String, active: String, name: String, skip_conflicts: Vec<String>) -> Result<PakPresetResult, String> {
    let config = crate::config::load_config();
    let preset = config.pak_presets.iter().find(|preset| preset.name == name && preset_belongs(preset, &game_id)).ok_or("预设不存在")?;
    let _guard = PAK_LOCK.lock().map_err(|e| format!("管理锁不可用: {e}"))?;
    let (r, a) = roots(&repo, &active)?;
    Ok(apply_pak_entries(&r, &a, &preset.entries, &skip_conflicts))
}

#[tauri::command]
pub fn pak_toggle(repo: String, active: String, character: String, name: String, enable: bool) -> Result<(), String> {
    let _guard = PAK_LOCK.lock().map_err(|e| e.to_string())?;
    let (r, a) = roots(&repo, &active)?;
    toggle_locked(&r, &a, &character, &name, enable)
}

fn toggle_locked(r: &Path, a: &Path, character: &str, name: &str, enable: bool) -> Result<(), String> {
    let repo_mod = safe_child(r, character, name)?;
    let slot = safe_child(a, character, name)?;
    let repo_meta = fs::symlink_metadata(&repo_mod).map_err(|e| format!("读取仓库 Mod 目录失败: {e}"))?;
    if is_link(&repo_meta) || !repo_meta.is_dir() {
        return Err("仓库 Mod 目录无效或包含重解析点".into());
    }
    groups(&repo_mod)?;

    if enable {
        let canon_repo_mod = fs::canonicalize(&repo_mod).map_err(|e| e.to_string())?;
        if a.exists() {
            match junction::inspect_active_slot(&slot, r)? {
                ActiveSlot::Absent => (),
                ActiveSlot::JunctionToRepo { canonical_target } if canonical_target == canon_repo_mod => return Ok(()),
                ActiveSlot::RealDir => return Err("游戏生效目录已存在同名实体文件夹，请先在顶部迁移或手动处理后再启用".into()),
                ActiveSlot::ForeignLink(reason) => return Err(format!("游戏生效目录已存在外部链接 ({reason})，未覆盖")),
                ActiveSlot::JunctionToRepo { .. } | ActiveSlot::DanglingJunctionToRepo => return Err("游戏生效目录已有同位联接冲突，请手动检查".into()),
                ActiveSlot::OtherFile => return Err("游戏生效目录存在同名文件冲突，无法创建目录联接".into()),
            }
        }
        junction::create_junction(&slot, &repo_mod)
    } else {
        if !a.exists() {
            return Ok(());
        }
        let canon_repo_mod = fs::canonicalize(&repo_mod).map_err(|e| e.to_string())?;
        match junction::inspect_active_slot(&slot, r)? {
            ActiveSlot::Absent => Ok(()),
            ActiveSlot::JunctionToRepo { canonical_target } if canonical_target == canon_repo_mod => {
                junction::remove_junction(&slot, r)?;
                cleanup_empty_active_char_dir(a, character);
                Ok(())
            }
            ActiveSlot::JunctionToRepo { .. } => Err("生效目录中的联接指向仓库内其他目录，已拒绝移除".into()),
            ActiveSlot::DanglingJunctionToRepo => Err("生效目录中的联接目标不存在，无法确认归属，已拒绝移除".into()),
            ActiveSlot::RealDir => Err("游戏生效目录是实体文件夹而非目录联接，请先迁移到仓库后再停用".into()),
            ActiveSlot::ForeignLink(reason) => Err(format!("生效目录是外部链接 ({reason})，已拒绝移除")),
            ActiveSlot::OtherFile => Err("游戏生效目录存在同名普通文件，未做修改".into()),
        }
    }
}
