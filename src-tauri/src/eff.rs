//! EFF（终末地第二加载器）Mod 管理：独立 Mod 仓库 + 游戏生效目录（plugin\mods）目录联接。
//!
//! 模型与 PAK 游戏一致：
//! - 仓库：`<repo>/<角色>/<Mod>`（Mod 实体，按角色分文件夹；不生成缩略图）
//! - 生效目录：`<游戏目录>/plugin/mods/<Mod>` 是指向仓库对应 Mod 的目录联接
//! - 启用 = 建联接，停用 = 删联接；EFF 需在 `eff.ini` 里 `allow_mod_junctions=true` 才识别联接
//!
//! 角色识别只看 Mod 内容（`mod.ini` 里的 `actor/<类型>/<代号>` 资源路径与
//! `.eff-studio-export.json`），不看文件夹名 / Mod 名。

use crate::config::Game;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// 只有终末地支持 EFF
pub fn supports(game: &Game) -> bool {
    game.id == "endfield"
}

/// 无法识别角色时仓库中使用的分类目录
pub const ROLE_FALLBACK: &str = "未识别";

/// 内部资源代号与公开角色名不一致的映射（其余通过别名表匹配）
const EFF_CODE_ROLE: &[(&str, &str)] = &[("seraph", "赛希"), ("zhuangfy", "庄方宜"), ("mimino", "米米诺")];

#[derive(Debug, Clone, Serialize)]
pub struct EffState {
    pub supported: bool,
    pub configured: bool,
    pub repo: String,
    pub active: String,
    pub active_auto: bool,
    pub junction_enabled: bool,
    pub eff_ini: String,
    pub setup_ignored: bool,
    /// 生效目录中尚未纳管的实体 Mod 文件夹名
    pub unmanaged: Vec<String>,
    /// 生效目录中指向 EFF 仓库的目录联接数量（用于发现 eff.ini 被 EFF 更新重置）
    pub active_links: usize,
    /// 当前已安装的 EFF 版本（读取 plugin/eff.dll 版本资源，未检测到为空）
    pub eff_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffMod {
    pub character: String,
    pub name: String,
    pub enabled: bool,
    pub conflict: bool,
    pub preview: String,
    pub modified: u64,
    pub suspect: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffGroup {
    pub name: String,
    pub mods: Vec<EffMod>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffImportAnalysis {
    pub name: String,
    pub character: String,
    pub looks_eff: bool,
    pub looks_xxmi: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffImportResult {
    pub character: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct EffMigrateResult {
    pub moved: Vec<String>,
    pub skipped: Vec<String>,
}

// ===== 路径与基础工具 =====

fn clean_path(input: &str) -> String {
    let text = input.trim().replace('/', "\\");
    let stripped = text
        .strip_prefix(r"\\?\")
        .filter(|rest| !rest.to_ascii_uppercase().starts_with(r"UNC\"))
        .unwrap_or(&text);
    stripped.trim_end_matches('\\').to_string()
}

fn is_link(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

fn read_file_head(path: &Path, limit: u64) -> Option<String> {
    use std::io::Read;
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref().take(limit).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).to_string())
}

fn read_dirs(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("读取目录失败: {e}"))?.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if meta.is_dir() && !is_link(&meta) {
            out.push(p);
        }
    }
    Ok(out)
}

fn validate_segment(value: &str, label: &str) -> Result<(), String> {
    let mut parts = Path::new(value).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(part)), None)
            if !value.trim().is_empty()
                && !value.ends_with([' ', '.'])
                && part.to_string_lossy() == value
                && !value.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) =>
        {
            Ok(())
        }
        _ => Err(format!("{label}必须是单个合法目录名")),
    }
}

fn sanitize_name(input: &str) -> String {
    let s: String = input
        .trim()
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    s.trim_end_matches([' ', '.']).to_string()
}

// ===== 生效目录推断 =====

/// 解析 EFF 生效目录（plugin\mods）。返回 (路径, 是否自动推断)。
pub fn resolve_active(game: &Game) -> (Option<String>, bool) {
    let explicit = game.eff_active.trim();
    if !explicit.is_empty() {
        return (Some(clean_path(explicit)), false);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let gp = game.game_path.trim();
    if !gp.is_empty() {
        let p = Path::new(gp);
        let base = if p.is_file() {
            p.parent().map(Path::to_path_buf)
        } else if p.is_dir() {
            Some(p.to_path_buf())
        } else {
            None
        };
        if let Some(base) = base {
            candidates.push(base.join("plugin").join("mods"));
        }
    }
    if let Some((folder, _)) = crate::launch::read_xxmi_game_folder("EFMI") {
        let folder = folder.trim();
        if !folder.is_empty() {
            candidates.push(Path::new(folder).join("plugin").join("mods"));
        }
    }
    for cand in candidates {
        // 以 plugin 目录存在作为识别依据（mods 目录可能尚未创建）
        if cand.parent().is_some_and(|p| p.is_dir()) {
            return (Some(clean_path(&cand.to_string_lossy())), true);
        }
    }
    (None, true)
}

fn active_dir(game: &Game) -> Option<PathBuf> {
    resolve_active(game).0.map(PathBuf::from)
}

pub(crate) fn plugin_dir(game: &Game) -> Option<PathBuf> {
    active_dir(game).and_then(|a| a.parent().map(Path::to_path_buf))
}

fn eff_ini_path(game: &Game) -> Option<PathBuf> {
    plugin_dir(game).map(|p| p.join("eff.ini"))
}

fn read_junction_enabled(ini: &Path) -> bool {
    let Ok(text) = fs::read_to_string(ini) else { return false };
    let mut in_compat = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            in_compat = t[1..t.len() - 1].trim().eq_ignore_ascii_case("Compatibility");
            continue;
        }
        if in_compat {
            if let Some((k, v)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("allow_mod_junctions") {
                    return v.trim().eq_ignore_ascii_case("true");
                }
            }
        }
    }
    false
}

fn list_unmanaged(active: Option<&Path>) -> Vec<String> {
    let Some(active) = active else { return Vec::new() };
    let Ok(entries) = fs::read_dir(active) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        // 只把 EFF 结构的实体目录算作待迁移 Mod
        if p.join("mod.ini").is_file() {
            out.push(file_name(&p));
        }
    }
    out.sort();
    out
}

fn count_active_links(active: Option<&Path>, repo: &str) -> usize {
    let repo_trimmed = repo.trim();
    if repo_trimmed.is_empty() {
        return 0;
    }
    let Some(active) = active else { return 0 };
    let Ok(repo_canon) = fs::canonicalize(repo_trimmed) else { return 0 };
    let Ok(entries) = fs::read_dir(active) else { return 0 };
    let mut count = 0;
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if !is_link(&meta) {
            continue;
        }
        if let Ok(Some(target)) = crate::pak::junction::read_junction_target(&p) {
            if let Ok(t) = fs::canonicalize(&target) {
                if t.starts_with(&repo_canon) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// 读取当前状态（不修改任何配置）
pub fn state(game: &Game) -> EffState {
    let (active, active_auto) = resolve_active(game);
    let active_path = active.as_deref().map(PathBuf::from);
    let ini = eff_ini_path(game).unwrap_or_default();
    let junction_enabled = ini.is_file() && read_junction_enabled(&ini);
    EffState {
        supported: supports(game),
        configured: !game.eff_repo.trim().is_empty(),
        repo: clean_path(&game.eff_repo),
        active: active.clone().unwrap_or_default(),
        active_auto,
        junction_enabled,
        eff_ini: ini.to_string_lossy().to_string(),
        setup_ignored: game.eff_setup_ignored,
        unmanaged: list_unmanaged(active_path.as_deref()),
        active_links: count_active_links(active_path.as_deref(), &game.eff_repo),
        eff_version: crate::eff_update::installed_version(game),
    }
}

/// 设置 EFF 仓库：必须是已存在的独立普通文件夹，与生效目录互不包含，且不能放在游戏目录内
pub fn set_repo(game: &mut Game, repo: &str) -> Result<(), String> {
    let clean = crate::pak::validate_plain_dir(repo, "EFF Mod 仓库")?;
    if let Some(active) = active_dir(game) {
        if active.is_dir() {
            crate::pak::ensure_disjoint(&clean, &active.to_string_lossy())?;
            // 禁止把仓库放在游戏目录内（plugin 的上一级）
            if let Some(game_root) = active.parent().and_then(|p| p.parent()) {
                if let (Ok(r), Ok(g)) = (fs::canonicalize(&clean), fs::canonicalize(game_root)) {
                    if r.starts_with(&g) {
                        return Err("EFF Mod 仓库不能放在游戏目录内，请选择游戏目录之外的独立文件夹".into());
                    }
                }
            }
        }
    }
    game.eff_repo = clean;
    Ok(())
}

/// 手动指定 EFF 生效目录（plugin\mods）
pub fn set_active(game: &mut Game, active: &str) -> Result<(), String> {
    let clean = crate::pak::validate_plain_dir(active, "EFF 生效目录")?;
    if !game.eff_repo.trim().is_empty() {
        crate::pak::ensure_disjoint(&clean, &game.eff_repo)?;
    }
    game.eff_active = clean;
    Ok(())
}

/// 在用户确认后，写入 `plugin/eff.ini` 的 `[Compatibility] allow_mod_junctions=<enabled>`（改前备份）
pub fn set_junctions(game: &Game, enabled: bool) -> Result<(), String> {
    let Some(ini) = eff_ini_path(game) else {
        return Err("未能检测到 EFF 生效目录（plugin\\mods），请先在系统设置中选择".into());
    };
    if !ini.is_file() {
        return Err(format!("未找到 EFF 配置文件：{}", ini.display()));
    }
    // 已是目标状态时不重复写入，也不额外产生备份
    if read_junction_enabled(&ini) == enabled {
        return Ok(());
    }
    let original = fs::read_to_string(&ini).map_err(|e| format!("读取 eff.ini 失败: {e}"))?;
    let newline = if original.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = original
        .split('\n')
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();

    let mut section_start: Option<usize> = None;
    let mut section_end: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            if section_start.is_some() {
                section_end = Some(i);
                break;
            }
            if t[1..t.len() - 1].trim().eq_ignore_ascii_case("Compatibility") {
                section_start = Some(i);
            }
        }
    }

    if let Some(start) = section_start {
        let end = section_end.unwrap_or(lines.len());
        let mut replaced = false;
        for line in lines.iter_mut().take(end).skip(start + 1) {
            let t = line.trim();
            if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
                continue;
            }
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("allow_mod_junctions") {
                    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
                    *line = format!("{indent}allow_mod_junctions={enabled}");
                    replaced = true;
                    break;
                }
            }
        }
        if !replaced {
            lines.insert(start + 1, format!("allow_mod_junctions={enabled}"));
        }
    } else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("[Compatibility]".to_string());
        lines.push(format!("allow_mod_junctions={enabled}"));
        lines.push(String::new());
    }

    let mut result = lines.join(newline);
    if original.ends_with('\n') && !result.ends_with(newline) {
        result.push_str(newline);
    }
    let backup = ini.with_file_name("eff.ini.emm-backup");
    if !backup.exists() {
        fs::copy(&ini, &backup).map_err(|e| format!("备份 eff.ini 失败: {e}"))?;
    }
    fs::write(&ini, result).map_err(|e| format!("写入 eff.ini 失败: {e}"))?;
    Ok(())
}

/// 开启目录联接（`set_junctions(game, true)` 的便捷包装）
pub fn enable_junctions(game: &Game) -> Result<(), String> {
    set_junctions(game, true)
}

// ===== 目录联接 =====

fn junction_points_to(link: &Path, target: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(link) else { return false };
    if !is_link(&meta) {
        return false;
    }
    match crate::pak::junction::read_junction_target(link) {
        Ok(Some(t)) => {
            let tp = Path::new(&t);
            match (fs::canonicalize(tp), fs::canonicalize(target)) {
                (Ok(a), Ok(b)) => a == b,
                _ => clean_path(&t).eq_ignore_ascii_case(&clean_path(&target.to_string_lossy())),
            }
        }
        _ => false,
    }
}

/// (是否正指向目标, 是否存在冲突/其它占用)
fn slot_status(slot: &Path, target: &Path) -> (bool, bool) {
    match fs::symlink_metadata(slot) {
        Err(_) => (false, false),
        Ok(meta) => {
            if is_link(&meta) {
                if junction_points_to(slot, target) {
                    (true, false)
                } else {
                    (false, true)
                }
            } else {
                (false, true)
            }
        }
    }
}

fn roots(game: &Game) -> Result<(PathBuf, PathBuf), String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库，请先在系统设置中配置".into());
    }
    let repo_path = fs::canonicalize(repo).map_err(|e| format!("无法访问 EFF Mod 仓库: {e}"))?;
    let active = resolve_active(game)
        .0
        .ok_or("未能检测到 EFF 生效目录（plugin\\mods），请先在系统设置中选择")?;
    Ok((repo_path, PathBuf::from(active)))
}

// ===== 扫描与合并 =====

fn find_preview(dir: &Path) -> String {
    // 用户自定义封面优先（与 XXMI 的 find_cover 一致），其次 Mod 自带 preview
    ["_cover.png", "_cover.jpg", "_cover.webp", "preview.jpg", "preview.png", "preview.jpeg", "preview.webp"]
        .iter()
        .find(|n| dir.join(n).is_file())
        .map(|n| n.to_string())
        .unwrap_or_default()
}

fn mod_modified(dir: &Path) -> u64 {
    fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 扫描 EFF 仓库里的全部 Mod（按角色分组），并检查生效目录的联接状态
pub fn scan_groups(game: &Game) -> Result<Vec<EffGroup>, String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Ok(Vec::new());
    }
    let repo_root = Path::new(repo);
    if !repo_root.is_dir() {
        return Ok(Vec::new());
    }
    let active = active_dir(game).filter(|p| p.is_dir());
    let mut roles = read_dirs(repo_root)?;
    roles.sort();
    let mut groups = Vec::new();
    for role_dir in roles {
        let role_name = file_name(&role_dir);
        if role_name.is_empty() {
            continue;
        }
        let mut mod_dirs = read_dirs(&role_dir)?;
        mod_dirs.sort();
        let mut mods = Vec::new();
        for mod_dir in mod_dirs {
            let name = file_name(&mod_dir);
            if name.is_empty() {
                continue;
            }
            let (enabled, conflict) = match active.as_deref() {
                Some(a) => slot_status(&a.join(&name), &mod_dir),
                None => (false, false),
            };
            let preview = if conflict { String::new() } else { find_preview(&mod_dir) };
            let suspect = if looks_like_xxmi_dir(&mod_dir) { Some("xxmi".to_string()) } else { None };
            mods.push(EffMod {
                character: role_name.clone(),
                name,
                enabled,
                conflict,
                preview,
                modified: mod_modified(&mod_dir),
                suspect,
            });
        }
        if !mods.is_empty() {
            groups.push(EffGroup { name: role_name, mods });
        }
    }
    Ok(groups)
}

/// 把 EFF Mod 合并进 XXMI 扫描结果（仅终末地）
pub fn merge_into(groups: &mut Vec<crate::scan::CharacterGroup>, game: &Game) {
    if !supports(game) {
        return;
    }
    let Ok(eff_groups) = scan_groups(game) else { return };
    let repo = clean_path(&game.eff_repo);
    for eg in eff_groups {
        let idx = groups.iter().position(|g| g.name == eg.name);
        let group = match idx {
            Some(i) => &mut groups[i],
            None => {
                let (pinyin, pinyin_initials) = crate::scan::make_pinyin(&eg.name);
                groups.push(crate::scan::CharacterGroup {
                    name: eg.name.clone(),
                    mods: Vec::new(),
                    cover: String::new(),
                    enabled_count: 0,
                    total_count: 0,
                    pinyin,
                    pinyin_initials,
                });
                groups.last_mut().expect("just pushed")
            }
        };
        for em in eg.mods {
            let preview = if em.conflict { String::new() } else { em.preview };
            group.mods.push(crate::scan::ModEntry {
                name: em.name.clone(),
                character: em.character.clone(),
                folder_name: em.name.clone(),
                enabled: em.enabled,
                rel_path: format!("eff:{}/{}", em.character, em.name),
                has_cover: !preview.is_empty(),
                // 与 XXMI 的 ModEntry.cover 语义一致：只存纯文件名，前端负责拼 folder_name/cover
                cover: preview,
                modified: em.modified,
                conflict: em.conflict,
                loader: "eff".to_string(),
                base_path: if repo.is_empty() { None } else { Some(repo.clone()) },
                suspect: em.suspect,
            });
        }
        group.enabled_count = group.mods.iter().filter(|m| m.enabled).count();
        group.total_count = group.mods.len();
    }
}

// ===== 启用 / 停用 =====

pub fn toggle(game: &Game, character: &str, name: &str, enabled: bool) -> Result<(), String> {
    let (repo, active) = roots(game)?;
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let target = repo.join(character).join(name);
    let meta = fs::symlink_metadata(&target).map_err(|e| format!("仓库 Mod 目录不存在: {e}"))?;
    if !meta.is_dir() || is_link(&meta) {
        return Err("仓库 Mod 不是普通目录".into());
    }
    let slot = active.join(name);
    if enabled {
        if let Ok(existing) = fs::symlink_metadata(&slot) {
            if is_link(&existing) && junction_points_to(&slot, &target) {
                return Ok(());
            }
            return Err(format!("生效目录已存在同名项，无法启用: {}", slot.display()));
        }
        fs::create_dir_all(&active).map_err(|e| format!("创建 EFF 生效目录失败: {e}"))?;
        crate::pak::junction::create_junction(&slot, &target)
    } else {
        match fs::symlink_metadata(&slot) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("读取生效目录失败: {e}")),
            Ok(meta) => {
                if !is_link(&meta) {
                    return Err("生效目录中的同名项不是目录联接，未操作".into());
                }
                if !junction_points_to(&slot, &target) {
                    return Err("生效目录中的联接未指向该 Mod，未操作".into());
                }
                fs::remove_dir(&slot).map_err(|e| format!("移除目录联接失败: {e}"))
            }
        }
    }
}

/// 把 EFF 仓库中的 Mod 移动到另一个角色目录（装错角色的纠正）：
/// 目标角色目录不存在时自动创建；已启用的 Mod 会同步重建生效目录中的目录联接；
/// 移空后的源角色文件夹会被清理（EFF 仓库只保留有内容的角色文件夹）。
pub fn move_mod(
    game: &Game,
    from_character: &str,
    name: &str,
    to_character: &str,
) -> Result<(), String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库".into());
    }
    validate_segment(from_character, "源角色名")?;
    validate_segment(name, "Mod 名")?;
    validate_segment(to_character, "目标角色名")?;
    if from_character == to_character {
        return Ok(());
    }
    let repo_root = fs::canonicalize(repo).map_err(|e| format!("无法访问 EFF Mod 仓库: {e}"))?;
    let src_dir = repo_root.join(from_character).join(name);
    let src_meta = fs::symlink_metadata(&src_dir).map_err(|e| format!("源 Mod 不存在: {e}"))?;
    if !src_meta.is_dir() || is_link(&src_meta) {
        return Err("源 Mod 不是普通目录".into());
    }

    let dst_role_dir = repo_root.join(to_character);
    let created_role_dir = match fs::symlink_metadata(&dst_role_dir) {
        Ok(meta) => {
            if !meta.is_dir() || is_link(&meta) {
                return Err(format!("目标角色目录无效: {to_character}"));
            }
            false
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&dst_role_dir).map_err(|e| format!("创建目标角色目录失败: {e}"))?;
            true
        }
        Err(e) => return Err(format!("读取目标角色目录失败: {e}")),
    };
    let dst_dir = dst_role_dir.join(name);
    let cleanup_new_role = |created: bool| {
        if created {
            let _ = fs::remove_dir(&dst_role_dir);
        }
    };
    if fs::symlink_metadata(&dst_dir).is_ok() {
        cleanup_new_role(created_role_dir);
        return Err(format!(
            "目标角色「{to_character}」已存在同名 Mod，请先处理同名 Mod 再移动"
        ));
    }

    // 检查生效目录里的联接：若指向源 Mod，移动后必须重建，否则会变成失效联接
    let slot = active_dir(game).map(|a| a.join(name));
    let was_enabled = match &slot {
        Some(slot) => match fs::symlink_metadata(slot) {
            Ok(meta) if is_link(&meta) && junction_points_to(slot, &src_dir) => true,
            Ok(_) => {
                cleanup_new_role(created_role_dir);
                return Err("生效目录已存在同名项，请先处理后再移动".into());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => {
                cleanup_new_role(created_role_dir);
                return Err(format!("读取生效目录失败: {e}"));
            }
        },
        None => false,
    };

    let access_hint = |e: &std::io::Error, action: &str| {
        if e.raw_os_error() == Some(5) {
            format!(
                "{action}失败：拒绝访问。请先关闭游戏以及可能打开该 Mod 文件夹的资源管理器窗口，再重试移动。"
            )
        } else {
            format!("{action}失败: {e}")
        }
    };
    if was_enabled {
        let slot = slot.as_ref().expect("checked above");
        fs::remove_dir(slot).map_err(|e| access_hint(&e, "移除旧目录联接"))?;
    }
    if let Err(e) = fs::rename(&src_dir, &dst_dir) {
        if was_enabled {
            let _ = crate::pak::junction::create_junction(slot.as_ref().unwrap(), &src_dir);
        }
        cleanup_new_role(created_role_dir);
        return Err(access_hint(&e, "移动目录"));
    }
    if was_enabled {
        let slot = slot.as_ref().expect("checked above");
        if let Err(e) = crate::pak::junction::create_junction(slot, &dst_dir) {
            // 尽量回滚，避免启用状态丢失
            let _ = fs::rename(&dst_dir, &src_dir);
            let _ = crate::pak::junction::create_junction(slot, &src_dir);
            cleanup_new_role(created_role_dir);
            return Err(format!("重建目录联接失败: {e}"));
        }
    }
    // 源角色已空则清理，保持仓库里只保留有内容的角色文件夹
    let _ = fs::remove_dir(repo_root.join(from_character));
    Ok(())
}

/// 删除 EFF 仓库中的 Mod（移入回收站，可恢复）；若已启用则先移除生效目录中的目录联接，
/// 移空后的角色文件夹会被清理（EFF 仓库只保留有内容的角色文件夹）。
pub fn delete_mod(game: &Game, character: &str, name: &str) -> Result<(), String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库".into());
    }
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let repo_root = fs::canonicalize(repo).map_err(|e| format!("无法访问 EFF Mod 仓库: {e}"))?;
    let target = repo_root.join(character).join(name);
    let meta = fs::symlink_metadata(&target).map_err(|e| format!("Mod 目录不存在: {e}"))?;
    if !meta.is_dir() || is_link(&meta) {
        return Err("EFF Mod 不是普通目录".into());
    }

    if let Some(slot) = active_dir(game).map(|a| a.join(name)) {
        match fs::symlink_metadata(&slot) {
            Ok(m) if is_link(&m) && junction_points_to(&slot, &target) => {
                fs::remove_dir(&slot).map_err(|e| format!("移除目录联接失败: {e}"))?;
            }
            Ok(_) => return Err("生效目录存在同名项，请先处理后再删除".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("读取生效目录失败: {e}")),
        }
    }

    trash::delete(&target).map_err(|e| format!("移到回收站失败: {e}"))?;
    let _ = fs::remove_dir(repo_root.join(character));
    Ok(())
}

/// 单选模式（EFF）：仅在同一加载器内互斥
pub fn toggle_exclusive(game: &Game, character: &str, name: &str) -> Result<Vec<String>, String> {
    let (repo, active) = roots(game)?;
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let role_dir = repo.join(character);
    let mut disabled = Vec::new();
    for mod_dir in read_dirs(&role_dir)? {
        let other = file_name(&mod_dir);
        if other.is_empty() || other == name {
            continue;
        }
        let slot = active.join(&other);
        if junction_points_to(&slot, &mod_dir) {
            fs::remove_dir(&slot).map_err(|e| format!("停用 {other} 失败: {e}"))?;
            disabled.push(other);
        }
    }
    toggle(game, character, name, true)?;
    Ok(disabled)
}

// ===== 迁移（实体 Mod → 仓库 + 原位联接） =====

pub fn migrate(game: &Game) -> Result<EffMigrateResult, String> {
    let (repo, active) = roots(game)?;
    let mut result = EffMigrateResult::default();
    if !active.is_dir() {
        return Err(format!("EFF 生效目录不存在：{}", active.display()));
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(&active)
        .map_err(|e| format!("读取 EFF 生效目录失败: {e}"))?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();

    for dir in entries {
        let Ok(meta) = fs::symlink_metadata(&dir) else { continue };
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        if !dir.join("mod.ini").is_file() {
            continue;
        }
        let name = file_name(&dir);
        if name.is_empty() {
            continue;
        }
        let character = recognize_character(&dir).unwrap_or_else(|| ROLE_FALLBACK.to_string());
        let role_dir = repo.join(&character);
        let target = role_dir.join(&name);
        if target.exists() {
            result.skipped.push(format!("{name}：仓库中已存在 {character}/{name}"));
            continue;
        }
        if let Err(e) = fs::create_dir_all(&role_dir) {
            result.skipped.push(format!("{name}：创建角色目录失败（{e}）"));
            continue;
        }
        if let Err(e) = crate::import_mod::move_dir_all(&dir, &target) {
            result.skipped.push(format!("{name}：移动到仓库失败（{e}）"));
            continue;
        }
        // 原位换成指向仓库的目录联接
        if let Err(e) = crate::pak::junction::create_junction(&dir, &target) {
            // 联接创建失败：尝试把 Mod 移回原位，避免留在仓库里不可用
            let _ = crate::import_mod::move_dir_all(&target, &dir);
            result.skipped.push(format!("{name}：创建联接失败（{e}）"));
            continue;
        }
        result.moved.push(format!("{character}/{name}"));
    }
    Ok(result)
}

// ===== 角色识别（只看文件内容） =====

fn actor_tokens(text: &str) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with(';') || t.starts_with('#') {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        let mut search_from = 0usize;
        while let Some(pos) = lower[search_from..].find("actor/") {
            let after_actor = search_from + pos + 6;
            let rest = &lower[after_actor..];
            if let Some(slash) = rest.find('/') {
                let after_gender = after_actor + slash + 1;
                let code: String = lower[after_gender..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if code.len() >= 2 && !["girl", "lady", "boy", "male", "female", "npc"].contains(&code.as_str()) {
                    *counts.entry(code).or_default() += 1;
                }
            }
            search_from = after_actor;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

fn map_code_to_role(code: &str) -> Option<String> {
    let c = code.trim().to_ascii_lowercase();
    if c.is_empty() {
        return None;
    }
    for (k, v) in EFF_CODE_ROLE {
        if *k == c {
            return Some((*v).to_string());
        }
    }
    let names: Vec<String> = crate::characters::builtin_names("endfield")?
        .iter()
        .map(|s| s.to_string())
        .collect();
    let hit = crate::character_match::guess("endfield", &names, &c);
    if hit.is_empty() {
        None
    } else {
        Some(hit)
    }
}

fn character_from_ini_text(text: &str) -> Option<String> {
    let tokens = actor_tokens(text);
    let (tok, count) = tokens.first()?;
    // 只有唯一最高频的代号才自动判定；并列/多角色不猜
    if tokens.get(1).is_some_and(|(_, c)| *c == *count) {
        return None;
    }
    map_code_to_role(tok)
}

fn read_export_character(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join(".eff-studio-export.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get("character")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 仅根据 Mod 内容识别所属角色
pub fn recognize_character(mod_dir: &Path) -> Option<String> {
    let ini_text = read_file_head(&mod_dir.join("mod.ini"), 2 * 1024 * 1024)?;
    character_from_ini_text(&ini_text)
        .or_else(|| read_export_character(mod_dir).and_then(|c| map_code_to_role(&c)))
}

// ===== 加载器特征检测（错配检测） =====

fn ini_looks_eff(text: &str) -> bool {
    if text.contains("source.path=") || text.contains("source.asset=") {
        return true;
    }
    let has_mod_section = text.lines().any(|l| l.trim().eq_ignore_ascii_case("[Mod]"));
    let has_format = text
        .lines()
        .any(|l| l.trim_start().to_ascii_lowercase().starts_with("format="));
    has_mod_section && has_format
}

fn ini_looks_xxmi(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("[textureoverride") || lower.contains("[shaderoverride") {
        return true;
    }
    lower.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("hash") && t.contains('=')
    })
}

/// 目录是否是 EFF 结构（mod.ini 具备 EFF 特征）
pub fn looks_like_eff_dir(dir: &Path) -> bool {
    if dir.join("d3dx.ini").is_file() {
        return false;
    }
    read_file_head(&dir.join("mod.ini"), 64 * 1024).is_some_and(|t| ini_looks_eff(&t))
}

/// 目录是否是 XXMI / 3DMigoto 结构（d3dx.ini 或 ini 中含 Override 段 / hash=）
pub fn looks_like_xxmi_dir(dir: &Path) -> bool {
    if dir.join("d3dx.ini").is_file() {
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else { return false };
    let mut checked = 0;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ini"))
        {
            if checked >= 8 {
                break;
            }
            checked += 1;
            if read_file_head(&p, 64 * 1024).is_some_and(|t| ini_looks_xxmi(&t)) {
                return true;
            }
        }
    }
    false
}

fn locate_mod_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("mod.ini").is_file() {
        return Some(dir.to_path_buf());
    }
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..3 {
        let mut next = Vec::new();
        for d in level {
            let Ok(entries) = fs::read_dir(&d) else { continue };
            let mut subs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            subs.sort();
            for s in subs {
                if s.join("mod.ini").is_file() {
                    return Some(s);
                }
                next.push(s);
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    None
}

fn analyze_dir(root: &Path) -> EffImportAnalysis {
    let text = read_file_head(&root.join("mod.ini"), 2 * 1024 * 1024).unwrap_or_default();
    let looks_eff = ini_looks_eff(&text);
    let looks_xxmi = looks_like_xxmi_dir(root);
    let character = if looks_eff || text.is_empty() {
        character_from_ini_text(&text)
            .or_else(|| read_export_character(root).and_then(|c| map_code_to_role(&c)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    EffImportAnalysis {
        name: String::new(),
        character,
        looks_eff,
        looks_xxmi,
    }
}

fn source_display_name(src: &Path) -> String {
    let base = if src.is_dir() {
        file_name(src)
    } else {
        src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    };
    sanitize_name(&base)
}

/// 分析待导入的 EFF Mod（压缩包或文件夹），返回建议名称、识别角色与加载器特征
pub fn analyze_import(source: &str) -> Result<EffImportAnalysis, String> {
    let src = Path::new(source);
    if !src.exists() {
        return Err(format!("源文件不存在: {source}"));
    }
    let name = source_display_name(src);
    let mut info = if src.is_dir() {
        let root = locate_mod_root(src).unwrap_or_else(|| src.to_path_buf());
        analyze_dir(&root)
    } else if crate::import_mod::is_archive(src) {
        let temp = tempfile::Builder::new()
            .prefix("emm-eff-scan-")
            .tempdir()
            .map_err(|e| format!("创建临时目录失败: {e}"))?;
        crate::import_mod::extract_archive(src, temp.path())?;
        crate::import_mod::clean_junk(temp.path());
        let root = locate_mod_root(temp.path()).unwrap_or_else(|| temp.path().to_path_buf());
        analyze_dir(&root)
    } else {
        return Err("仅支持 zip / 7z / rar 压缩包或 Mod 文件夹".into());
    };
    info.name = name;
    Ok(info)
}

/// XXMI 导入分析用：检查目录/压缩包是否其实是 EFF 结构，并尽量识别角色
/// 返回 (looks_eff, looks_xxmi, eff_character)
pub fn inspect_path_for_eff(src: &Path) -> (bool, bool, String) {
    if src.is_dir() {
        let root = locate_mod_root(src).unwrap_or_else(|| src.to_path_buf());
        let info = analyze_dir(&root);
        return (info.looks_eff, info.looks_xxmi, info.character);
    }
    let ext = src
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext != "zip" {
        return (false, false, String::new());
    }
    let Ok(file) = fs::File::open(src) else { return (false, false, String::new()) };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return (false, false, String::new()) };
    let mut ini_list: Vec<(usize, usize)> = Vec::new(); // (depth, index)
    let mut names: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().replace('\\', "/");
        if entry.is_dir() {
            continue;
        }
        let lower = name.to_lowercase();
        if lower == "mod.ini" || lower.ends_with("/mod.ini") {
            let depth = name.matches('/').count();
            ini_list.push((depth, i));
        }
        names.push(lower);
    }
    let mut looks_eff = false;
    let mut looks_xxmi = names.iter().any(|n| n == "d3dx.ini" || n.ends_with("/d3dx.ini"));
    let mut character = String::new();
    ini_list.sort();
    for (_, idx) in ini_list.into_iter().take(4) {
        let Ok(mut entry) = zip.by_index(idx) else { continue };
        if entry.size() > 2 * 1024 * 1024 {
            continue;
        }
        let mut text = String::new();
        use std::io::Read;
        if entry.read_to_string(&mut text).is_err() {
            continue;
        }
        if ini_looks_eff(&text) {
            looks_eff = true;
            if character.is_empty() {
                character = character_from_ini_text(&text).unwrap_or_default();
            }
        }
        if ini_looks_xxmi(&text) {
            looks_xxmi = true;
        }
        if looks_eff && !character.is_empty() {
            break;
        }
    }
    (looks_eff, looks_xxmi, character)
}

// ===== 导入 =====

/// 导入到 EFF 仓库并按角色归档，同时在生效目录创建联接（默认启用）
pub fn import(game: &Game, source: &str, character: &str, name: &str) -> Result<EffImportResult, String> {
    let (repo, active) = roots(game)?;
    let character = character.trim();
    let default_name = if name.trim().is_empty() {
        source_display_name(Path::new(source))
    } else {
        name.trim().to_string()
    };
    let name = sanitize_name(&default_name);
    if character.is_empty() {
        return Err("请指定角色".into());
    }
    validate_segment(character, "角色名")?;
    validate_segment(&name, "Mod 名称")?;

    let src = Path::new(source);
    if !src.exists() {
        return Err(format!("源文件不存在: {source}"));
    }
    let target = repo.join(character).join(&name);
    if target.exists() {
        return Err(format!("仓库中已存在同名 Mod：{character}/{name}"));
    }
    let slot = active.join(&name);
    if fs::symlink_metadata(&slot).is_ok() {
        return Err(format!("生效目录中已存在同名项：{name}"));
    }

    fs::create_dir_all(repo.join(character)).map_err(|e| format!("创建角色目录失败: {e}"))?;

    let copy_result = if src.is_dir() {
        let root = locate_mod_root(src).unwrap_or_else(|| src.to_path_buf());
        let canon_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let canon_target = target.clone();
        if canon_target.starts_with(&canon_root) {
            return Err("目标位置位于源文件夹内部，已取消导入".into());
        }
        crate::import_mod::copy_dir_all(&root, &target)
    } else if crate::import_mod::is_archive(src) {
        let temp = tempfile::Builder::new()
            .prefix("emm-eff-import-")
            .tempdir()
            .map_err(|e| format!("创建临时目录失败: {e}"))?;
        crate::import_mod::extract_archive(src, temp.path())?;
        crate::import_mod::clean_junk(temp.path());
        let root = locate_mod_root(temp.path()).unwrap_or_else(|| temp.path().to_path_buf());
        if !root.join("mod.ini").is_file() {
            return Err("压缩包内未找到 EFF Mod 的 mod.ini".into());
        }
        crate::import_mod::copy_dir_all(&root, &target)
    } else {
        return Err("仅支持 zip / 7z / rar 压缩包或 Mod 文件夹".into());
    };
    if let Err(e) = copy_result {
        let _ = fs::remove_dir_all(&target);
        return Err(format!("复制 Mod 到仓库失败: {e}"));
    }

    if let Err(e) = crate::pak::junction::create_junction(&slot, &target) {
        let _ = fs::remove_dir_all(&target);
        return Err(format!("创建目录联接失败: {e}"));
    }
    Ok(EffImportResult { character: character.to_string(), name })
}

// ===== 打开文件夹 / 图片预览 / EFF 须知窗口 =====

/// 打开「终末地 EFF 模组必看」说明悬浮窗（与图片预览窗同款机制：置顶、可复用）。
/// 必须是 async 命令：非 async 命令在主线程执行，run_on_main_thread 的闭包
/// 会被 recv() 阻塞的主线程饿死，造成整个应用 IPC 死锁。
#[tauri::command]
pub async fn eff_open_notes(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let result = (|| -> Result<(), String> {
            let window = match handle.get_webview_window("eff-notes") {
                Some(w) => w,
                None => tauri::WebviewWindowBuilder::new(
                    &handle,
                    "eff-notes",
                    tauri::WebviewUrl::App("index.html?window=eff-notes".into()),
                )
                .title("终末地 EFF 模组必看")
                .inner_size(680.0, 780.0)
                .min_inner_size(430.0, 500.0)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .build()
                .map_err(|e| format!("创建 EFF 须知窗口失败: {e}"))?,
            };
            window.show().map_err(|e| format!("显示窗口失败: {e}"))?;
            window.set_focus().map_err(|e| format!("聚焦窗口失败: {e}"))?;
            Ok(())
        })();
        let _ = sender.send(result);
    })
    .map_err(|e| format!("调度窗口任务失败: {e}"))?;
    receiver.recv().map_err(|e| format!("获取窗口结果失败: {e}"))?
}

/// 保存 EFF Mod 的自定义缩略图：把图片字节写入仓库 Mod 目录的 `_cover.png`（与 XXMI 同体验）
pub fn save_cover(game: &Game, character: &str, name: &str, base64_data: &str) -> Result<String, String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库".into());
    }
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let dir = fs::canonicalize(Path::new(repo).join(character).join(name))
        .map_err(|e| format!("Mod 目录不存在: {e}"))?;
    let bytes = crate::base64_decode(base64_data)?;
    if bytes.is_empty() {
        return Err("图片数据为空".into());
    }
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("图片过大（超过 16 MiB），请压缩后再试".into());
    }
    fs::write(dir.join("_cover.png"), bytes).map_err(|e| format!("保存封面失败: {e}"))?;
    Ok("_cover.png".to_string())
}

pub fn open_folder(game: &Game, character: &str, name: &str) -> Result<(), String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库".into());
    }
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let dir = fs::canonicalize(Path::new(repo).join(character).join(name))
        .map_err(|e| format!("Mod 目录不存在: {e}"))?;
    tauri_plugin_opener::open_path(&dir, None::<&str>).map_err(|e| format!("打开文件夹失败: {e}"))
}

pub async fn open_image(
    app: tauri::AppHandle,
    game: &Game,
    character: &str,
    name: &str,
    cover: &str,
    title: &str,
) -> Result<(), String> {
    let repo = game.eff_repo.trim();
    if repo.is_empty() {
        return Err("尚未配置 EFF Mod 仓库".into());
    }
    validate_segment(character, "角色名")?;
    validate_segment(name, "Mod 名")?;
    let valid_name = Path::new(cover)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == cover);
    if !valid_name {
        return Err("图片文件名无效".into());
    }
    let dir = fs::canonicalize(Path::new(repo).join(character).join(name))
        .map_err(|e| format!("Mod 目录不存在: {e}"))?;
    let image = dir.join(cover);
    let canon_img = fs::canonicalize(&image).map_err(|e| format!("图片不存在: {e}"))?;
    if !canon_img.starts_with(&dir) || !canon_img.is_file() {
        return Err("图片路径无效".into());
    }
    crate::image_preview::show_preview(&app, &image.to_string_lossy(), title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_eff_mod(dir: &Path, actor: &str) -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(dir)?;
        fs::write(
            dir.join("mod.ini"),
            format!(
                "[Mod]\nformat=3\nid=test\n\n[Texture]\n\ndds=textures/a.dds\nsource.path=assets/beyond/arts/entity/actor/{actor}/textures/a.tga\nsource.asset=T_A\n"
            ),
        )?;
        fs::write(dir.join("preview.jpg"), b"jpg")?;
        Ok(())
    }

    #[test]
    fn recognizes_role_from_actor_path_and_export_json() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let zhuang = tmp.path().join("random_name_a");
        write_eff_mod(&zhuang, "lady/zhuangfy")?;
        assert_eq!(recognize_character(&zhuang).as_deref(), Some("庄方宜"));

        let mimo = tmp.path().join("random_name_b");
        write_eff_mod(&mimo, "girl/mimino")?;
        assert_eq!(recognize_character(&mimo).as_deref(), Some("米米诺"));

        // seraph 不在别名表里：通过 .eff-studio-export.json 的 character=xaihi 识别为赛希
        let xaihi = tmp.path().join("random_name_c");
        write_eff_mod(&xaihi, "girl/seraph")?;
        fs::write(xaihi.join(".eff-studio-export.json"), r#"{"character":"xaihi"}"#)?;
        assert_eq!(recognize_character(&xaihi).as_deref(), Some("赛希"));

        // 多角色并列时不猜
        let mixed = tmp.path().join("random_name_d");
        fs::create_dir_all(&mixed)?;
        fs::write(
            mixed.join("mod.ini"),
            "[Mod]\nformat=3\n[Texture]\nsource.path=assets/beyond/arts/entity/actor/girl/mimino/a.tga\nsource.path=assets/beyond/arts/entity/actor/lady/zhuangfy/b.tga\n",
        )?;
        assert_eq!(recognize_character(&mixed), None);
        Ok(())
    }

    #[test]
    fn detects_loader_signatures() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let eff = tmp.path().join("eff");
        write_eff_mod(&eff, "girl/mimino")?;
        assert!(looks_like_eff_dir(&eff));
        assert!(!looks_like_xxmi_dir(&eff));

        let xxmi = tmp.path().join("xxmi");
        fs::create_dir_all(&xxmi)?;
        fs::write(xxmi.join("mod.ini"), "[TextureOverrideTest]\nhash = abc123\n")?;
        assert!(!looks_like_eff_dir(&xxmi));
        assert!(looks_like_xxmi_dir(&xxmi));
        Ok(())
    }

    #[test]
    fn migrate_and_toggle_junctions() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let game_root = tmp.path().join("game");
        let plugin = game_root.join("plugin");
        let active = plugin.join("mods");
        let repo = tmp.path().join("eff-repo");
        fs::create_dir_all(&active)?;
        fs::create_dir_all(&repo)?;
        let mod_name = "weird_author_name";
        write_eff_mod(&active.join(mod_name), "girl/mimino")?;

        let game = Game {
            id: "endfield".into(),
            name: "明日方舟终末地".into(),
            kind: "xxmi".into(),
            mods_path: String::new(),
            pak_active: String::new(),
            pak_launcher: String::new(),
            pak_character_renames: Default::default(),
            presets: Vec::new(),
            sections: Vec::new(),
            mod_sections: Default::default(),
            mod_notes: Default::default(),
            pinned_mods: Vec::new(),
            character_order: Vec::new(),
            market_sources: Default::default(),
            gb_game_id: 0,
            gb_category_id: 0,
            game_path: game_root.to_string_lossy().into_owned(),
            launcher_path: String::new(),
            giml_path: String::new(),
            launch_mode: String::new(),
            launch_args: String::new(),
            eff_repo: repo.to_string_lossy().into_owned(),
            eff_active: active.to_string_lossy().into_owned(),
            eff_setup_ignored: false,
        };

        let res = migrate(&game)?;
        assert_eq!(res.skipped, Vec::<String>::new());
        assert_eq!(res.moved, vec![format!("米米诺/{mod_name}")]);
        let moved_dir = repo.join("米米诺").join(mod_name);
        assert!(moved_dir.join("mod.ini").is_file());
        let slot = active.join(mod_name);
        assert!(junction_points_to(&slot, &moved_dir));

        let groups = scan_groups(&game)?;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "米米诺");
        assert!(groups[0].mods[0].enabled);

        toggle(&game, "米米诺", mod_name, false)?;
        assert!(!slot.exists());
        assert!(moved_dir.is_dir());
        toggle(&game, "米米诺", mod_name, true)?;
        assert!(junction_points_to(&slot, &moved_dir));
        Ok(())
    }

    #[test]
    fn enabling_junctions_edits_eff_ini_with_backup() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let plugin = tmp.path().join("plugin");
        let active = plugin.join("mods");
        fs::create_dir_all(&active)?;
        let ini = plugin.join("eff.ini");
        fs::write(&ini, "[Hotkeys]\r\nreload=F10\r\n\r\n[Compatibility]\r\nlegacy_lua_panels=false\r\nallow_mod_junctions=false\r\n\r\n[Diagnostics]\r\ndetailed=false\r\n")?;
        let game = Game {
            id: "endfield".into(),
            name: "明日方舟终末地".into(),
            kind: "xxmi".into(),
            mods_path: String::new(),
            pak_active: String::new(),
            pak_launcher: String::new(),
            pak_character_renames: Default::default(),
            presets: Vec::new(),
            sections: Vec::new(),
            mod_sections: Default::default(),
            mod_notes: Default::default(),
            pinned_mods: Vec::new(),
            character_order: Vec::new(),
            market_sources: Default::default(),
            gb_game_id: 0,
            gb_category_id: 0,
            game_path: String::new(),
            launcher_path: String::new(),
            giml_path: String::new(),
            launch_mode: String::new(),
            launch_args: String::new(),
            eff_repo: String::new(),
            eff_active: active.to_string_lossy().into_owned(),
            eff_setup_ignored: false,
        };
        assert!(!state(&game).junction_enabled);
        enable_junctions(&game)?;
        assert!(state(&game).junction_enabled);
        let updated = fs::read_to_string(&ini)?;
        assert!(updated.contains("allow_mod_junctions=true"));
        assert!(updated.contains("legacy_lua_panels=false"));
        assert!(updated.contains("detailed=false"));
        assert!(plugin.join("eff.ini.emm-backup").is_file());
        Ok(())
    }

    #[test]
    fn set_junctions_toggles_allow_mod_junctions_both_ways() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let plugin = tmp.path().join("plugin");
        let active = plugin.join("mods");
        fs::create_dir_all(&active)?;
        let ini = plugin.join("eff.ini");
        fs::write(&ini, "[Compatibility]\r\nlegacy_lua_panels=false\r\nallow_mod_junctions=true\r\n\r\n[Diagnostics]\r\ndetailed=false\r\n")?;
        let game = test_eff_game(&tmp.path().join("repo"), &active);
        assert!(state(&game).junction_enabled);
        // 关闭：写入 false，其他配置原样保留
        set_junctions(&game, false)?;
        assert!(!state(&game).junction_enabled);
        let text = fs::read_to_string(&ini)?;
        assert!(text.contains("allow_mod_junctions=false"));
        assert!(text.contains("legacy_lua_panels=false"));
        assert!(text.contains("detailed=false"));
        // 备份保存的是首次修改前的配置（true），之后不会被覆盖
        let backup = fs::read_to_string(plugin.join("eff.ini.emm-backup"))?;
        assert!(backup.contains("allow_mod_junctions=true"));
        // 已是目标状态时幂等
        let before = fs::read_to_string(&ini)?;
        set_junctions(&game, false)?;
        assert_eq!(fs::read_to_string(&ini)?, before);
        // 重新开启
        set_junctions(&game, true)?;
        assert!(state(&game).junction_enabled);
        let text = fs::read_to_string(&ini)?;
        assert!(text.contains("allow_mod_junctions=true"));
        assert!(text.contains("detailed=false"));
        Ok(())
    }

    #[test]
    fn merged_eff_cover_is_bare_filename_with_custom_priority() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("eff-repo");
        let active = tmp.path().join("plugin").join("mods");
        fs::create_dir_all(&active)?;
        let mod_name = "Si Ink Mist";
        let mod_dir = repo.join("祀").join(mod_name);
        write_eff_mod(&mod_dir, "girl/siyin")?;
        fs::write(mod_dir.join("_cover.png"), b"custom")?;

        let game = Game {
            id: "endfield".into(),
            name: "明日方舟终末地".into(),
            kind: "xxmi".into(),
            mods_path: String::new(),
            pak_active: String::new(),
            pak_launcher: String::new(),
            pak_character_renames: Default::default(),
            presets: Vec::new(),
            sections: Vec::new(),
            mod_sections: Default::default(),
            mod_notes: Default::default(),
            pinned_mods: Vec::new(),
            character_order: Vec::new(),
            market_sources: Default::default(),
            gb_game_id: 0,
            gb_category_id: 0,
            game_path: String::new(),
            launcher_path: String::new(),
            giml_path: String::new(),
            launch_mode: String::new(),
            launch_args: String::new(),
            eff_repo: repo.to_string_lossy().into_owned(),
            eff_active: active.to_string_lossy().into_owned(),
            eff_setup_ignored: false,
        };
        let mut groups: Vec<crate::scan::CharacterGroup> = Vec::new();
        merge_into(&mut groups, &game);
        let group = groups.iter().find(|g| g.name == "祀").expect("group 祀");
        let m = group.mods.iter().find(|m| m.name == mod_name).expect("mod");
        assert_eq!(m.cover, "_cover.png");
        assert_eq!(m.folder_name, mod_name);
        assert!(m.has_cover);
        assert_eq!(m.loader, "eff");
        Ok(())
    }

    fn test_eff_game(repo: &Path, active: &Path) -> Game {
        Game {
            id: "endfield".into(),
            name: "明日方舟终末地".into(),
            kind: "xxmi".into(),
            mods_path: String::new(),
            pak_active: String::new(),
            pak_launcher: String::new(),
            pak_character_renames: Default::default(),
            presets: Vec::new(),
            sections: Vec::new(),
            mod_sections: Default::default(),
            mod_notes: Default::default(),
            pinned_mods: Vec::new(),
            character_order: Vec::new(),
            market_sources: Default::default(),
            gb_game_id: 0,
            gb_category_id: 0,
            game_path: String::new(),
            launcher_path: String::new(),
            giml_path: String::new(),
            launch_mode: String::new(),
            launch_args: String::new(),
            eff_repo: repo.to_string_lossy().into_owned(),
            eff_active: active.to_string_lossy().into_owned(),
            eff_setup_ignored: false,
        }
    }

    #[test]
    fn move_mod_creates_target_role_and_relinks_junction() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("eff-repo");
        let active = tmp.path().join("plugin").join("mods");
        fs::create_dir_all(&active)?;
        let mod_name = "Si Ink Mist";
        let src = repo.join("祀").join(mod_name);
        write_eff_mod(&src, "girl/siyin")?;
        let game = test_eff_game(&repo, &active);
        toggle(&game, "祀", mod_name, true)?;
        let slot = active.join(mod_name);
        assert!(junction_points_to(&slot, &src));

        move_mod(&game, "祀", mod_name, "米米诺")?;
        let dst = repo.join("米米诺").join(mod_name);
        assert!(dst.is_dir());
        assert!(dst.join("mod.ini").is_file());
        assert!(!repo.join("祀").exists(), "移空后的源角色文件夹应被清理");
        assert!(junction_points_to(&slot, &dst), "启用状态与目录联接应指向新位置");
        let groups = scan_groups(&game)?;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "米米诺");
        assert!(groups[0].mods[0].enabled);
        Ok(())
    }

    #[test]
    fn move_mod_rejects_duplicate_in_target() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("eff-repo");
        let active = tmp.path().join("plugin").join("mods");
        fs::create_dir_all(&active)?;
        let mod_name = "Same Mod";
        let src = repo.join("祀").join(mod_name);
        write_eff_mod(&src, "girl/siyin")?;
        write_eff_mod(&repo.join("米米诺").join(mod_name), "girl/mimino")?;
        let game = test_eff_game(&repo, &active);
        toggle(&game, "祀", mod_name, true)?;

        assert!(move_mod(&game, "祀", mod_name, "米米诺").is_err());
        assert!(src.is_dir());
        assert!(junction_points_to(&active.join(mod_name), &src));
        Ok(())
    }

    #[test]
    fn delete_mod_checks_missing_and_occupied_slot() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("eff-repo");
        let active = tmp.path().join("plugin").join("mods");
        fs::create_dir_all(&active)?;
        let mod_name = "To Delete";
        let src = repo.join("祀").join(mod_name);
        write_eff_mod(&src, "girl/siyin")?;
        let game = test_eff_game(&repo, &active);

        assert!(delete_mod(&game, "祀", "Not Exists").is_err());
        // 生效目录被其它 Mod 的同名联接占用时拒绝删除
        let other = repo.join("米米诺").join(mod_name);
        write_eff_mod(&other, "girl/mimino")?;
        toggle(&game, "米米诺", mod_name, true)?;
        assert!(delete_mod(&game, "祀", mod_name).is_err());
        assert!(src.is_dir());
        assert!(junction_points_to(&active.join(mod_name), &other));
        Ok(())
    }

    #[test]
    fn state_counts_active_links_when_junctions_reset() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("eff-repo");
        let plugin = tmp.path().join("plugin");
        let active = plugin.join("mods");
        fs::create_dir_all(&active)?;
        let mod_name = "Link Mod";
        write_eff_mod(&repo.join("祀").join(mod_name), "girl/siyin")?;
        let game = test_eff_game(&repo, &active);
        toggle(&game, "祀", mod_name, true)?;
        // 模拟 EFF 更新把 allow_mod_junctions 重置为 false
        fs::write(
            plugin.join("eff.ini"),
            "[Hotkeys]\r\nreload=F10\r\n\r\n[Compatibility]\r\nallow_mod_junctions=false\r\n",
        )?;
        let st = state(&game);
        assert!(!st.junction_enabled);
        assert_eq!(st.active_links, 1);
        enable_junctions(&game)?;
        let st = state(&game);
        assert!(st.junction_enabled);
        assert_eq!(st.active_links, 1);
        Ok(())
    }
}

