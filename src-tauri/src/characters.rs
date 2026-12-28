//! 各游戏固化的角色文件夹名（写到程序里，切换游戏时按需创建）。
//! 来源：各游戏 Mods 目录现存的真实角色文件夹（扫描逻辑认定：排除 DISABLED_* / DO NOT MODIFY_* 管理目录）。

/// game id -> 该游戏全部角色文件夹名
pub const BUILTIN_CHARACTERS: &[(&str, &[&str])] = &[
    ("neverness", &[
        "NPC", "UI", "九原", "伊洛伊", "凛子", "功能", "卡厄斯", "哈尼娅",
        "哈索尔", "埃德加", "大世界", "女主", "娜娜莉", "安魂曲", "小吱", "尼察",
        "早雾", "武器", "沁红", "法蒂亚", "浔", "海月", "男主", "白藏", "真红",
        "翳", "薄荷", "赤子", "赤音", "载具", "达芙迪尔", "阿尔法德", "阿德勒", "黑鸟",
    ]),
    ("endfield", &[
        "NPC", "Other Misc", "UI", "伊冯", "余烬", "佩丽卡",
        "其他", "别礼", "功能", "卡契尔", "卡繆", "噗切娜",
        "埃特拉", "大世界", "大潘", "女主", "安塔尔", "庄方宜",
        "弧光", "弭弗", "提弗洛斯", "明河", "昼雪", "梨诺",
        "武器", "汤汤", "洁尔佩塔", "洛茜", "狼卫", "男主",
        "祀", "秋栗", "米米诺", "艾尔黛拉", "艾维文娜", "莱万汀", "萤石",
        "诀", "赛希", "小刻", "阿列什", "陈千语", "骏卫", "黎风",
    ]), // 44 个
    ("starrail", &[
        "Archer", "NPC", "Saber", "UI", "万敌", "三月七-存护",
        "三月七-巡猎", "不死途", "丹恒", "丹恒-腾荒", "丹恒-饮月", "乱破",
        "云璃", "佩拉", "停云", "光锥", "克拉拉", "其他",
        "刃", "刃-千治", "刻律德菈", "功能", "加拉赫", "卡芙卡",
        "卢卡", "大世界", "大丽花", "大黑塔", "女主", "姬子",
        "娜塔莎", "寒鸦", "布洛妮娅", "希儿", "希露瓦", "彦卿",
        "忘归人", "托帕&账账", "昔涟", "星期日", "景元", "杰帕德",
        "桂乃芬", "桑博", "椒丘", "波提欧", "流萤", "海瑟音",
        "火花", "灵砂", "爻光", "玲可", "瓦尔特", "男主",
        "白厄", "白露", "真珠", "真理医生", "知更鸟", "砂金",
        "符玄", "米沙", "素裳", "绯英", "缇宝", "罗刹",
        "翡翠", "艾丝妲", "花火", "藿藿", "虎克", "貊泽",
        "赛飞儿", "远坂凛", "遐蝶", "那刻夏", "银枝", "银狼",
        "银狼LV.999", "镜流", "长夜月", "阮梅", "阿兰", "阿格莱雅",
        "雪衣", "青雀", "风堇", "飞霄", "驭空", "黄泉",
        "黑塔", "黑天鹅", "阿哈", "艾莲", "姬子·启行", "吉尔伽美什", "砂金-戏浪", "知更鸟-晴歌",
    ]),
    ("wuthering", &[
        "NPC", "UI", "丹瑾", "丽贝卡", "仇远", "今汐",
        "其他", "凌阳", "功能", "千咲", "卜灵", "卡卡罗",
        "卡提希娅", "吟霖", "嘉贝莉娜", "坎特蕾拉", "夏空", "大世界",
        "奥古斯塔", "女主", "守岸人", "安可", "尤诺", "布兰特",
        "西格莉卡", "弗洛洛", "心", "忌炎", "折枝", "散华",
        "桃祈", "椿", "武器", "洛可可", "洛瑟菈", "清宵",
        "渊武", "滑翔翼", "灯灯", "炽霞", "爱弥斯", "珂莱塔",
        "琳奈", "男主", "白芷", "相里要", "秋水", "秧秧",
        "秧秧·玄翎", "穗穗", "绯雪", "维里奈", "莫宁", "莫特斐",
        "菲比", "赞妮", "载具", "达妮娅", "釉瑚", "鉴心",
        "锁暝", "长离", "陆·赫斯", "露帕", "露西", "安娜",
        "景燃", "莉莉", "露希尔",
    ]), // 69 个
    ("zenless", &[
        "11号", "NPC", "UI", "丽娜", "仪玄", "伊德海莉",
        "伊芙琳", "佩洛伊斯", "凯撒", "功能", "千夏", "南宫羽",
        "卢西娅", "可琳", "叶瞬光", "大世界", "奥菲丝&鬼火", "女主",
        "妮可", "安东", "安比", "希希芙", "希格莉德", "席德",
        "悠真", "扳机", "普罗米娅", "本", "朱鸢", "柏妮思",
        "柚叶", "柳", "格莉丝", "橘福福", "武器", "比利",
        "波可娜", "派派", "潘引壶", "照", "爱丽丝", "爱芮",
        "猫又", "珂蕾妲", "琉音", "男主", "真斗", "简",
        "维琳娜", "耀嘉音", "般岳", "艾莲", "苍角", "莱卡恩",
        "莱特", "蕾米埃尔", "薇薇安", "诺姆", "赛斯", "雅",
        "雨果", "零号·安比", "露西", "青衣", "菲欧妮", "卡芙卡", "克拉蕾", "洛克茜",
        "赛维里安", "挽昼", "星徽・比利・奇德", "知更鸟",
    ]),
    ("GenshinImpact", &[
        "Characters", "Objects", "Other", "Prune", "UI", "Uncategorized",
        "七七", "丝柯克", "丽莎", "久岐忍", "九条裟罗", "云堇",
        "伊安珊", "伊涅芙", "优菈", "克洛琳德", "八重神子", "兹白",
        "凝光", "刻晴", "北斗", "千织", "卡齐娜", "可莉",
        "哥伦比娅", "坎蒂丝", "埃洛伊", "夏沃蕾", "夏洛蒂", "多莉",
        "夜兰", "奈芙尔", "奥黛塔", "妮露", "娜维娅", "安柏",
        "宵宫", "尼可", "希格雯", "希诺宁", "恰斯卡", "早柚",
        "柯莱", "桑多涅", "梦见月瑞希", "沃雅妮莎", "派蒙", "流浪者",
        "烟绯", "爱可菲", "玛拉妮", "玛薇卡", "珊瑚宫心海", "珐露珊",
        "琳妮特", "琴", "瑶瑶", "瓦雷莎", "甘雨", "申鹤",
        "砂糖", "神里绫华", "纳西妲", "绮良良", "罗莎莉亚", "胡桃",
        "艾梅莉埃", "芙宁娜", "芭芭拉", "茜特菈莉", "荧", "莉奈娅",
        "莫娜", "莱依拉", "菈乌玛", "菲谢尔", "蓝砚", "薇斯纳",
        "行秋", "诺艾尔", "辛焱", "迪卢克", "迪奥娜", "迪希雅",
        "重云", "钟离", "闲云", "阿蕾奇诺", "雅珂达", "雷电将军",
        "香菱",
    ]), // 91 个
];

/// 取某游戏固化的角色名列表（非内置游戏返回 None）
pub fn builtin_names(game_id: &str) -> Option<&'static [&'static str]> {
    BUILTIN_CHARACTERS
        .iter()
        .find(|(id, _)| *id == game_id)
        .map(|(_, names)| *names)
}

/// 内置角色补齐结果
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BuiltinSyncResult {
    pub created_dirs: usize,
    pub existing_dirs: usize,
    pub covers_written: usize,
}

/// 补齐某游戏的内置角色目录与随包缩略图：
/// - 角色目录不存在则创建；已存在（包括用户自建）保持不动；
/// - 角色目录中已有封面图（`_cover.*` / `preview.*` / `cover.*` 或其它图片）则跳过，不覆盖用户封面；
/// - 没有封面时，用 `load_cover(角色名)` 读取随包缩略图并写入 `_cover.webp`。
/// 异环（PAK）、无内置名单的游戏、路径不含 mods 时不做任何事。
pub fn sync_builtin_characters<F>(
    game_id: &str,
    mods_path: &str,
    mut load_cover: F,
) -> Result<BuiltinSyncResult, String>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    let mut result = BuiltinSyncResult::default();
    if game_id == "neverness" || !crate::config::is_mods_path(mods_path) {
        return Ok(result);
    }
    let names = match builtin_names(game_id) {
        Some(n) => n,
        None => return Ok(result),
    };
    let root = std::path::Path::new(mods_path);
    for name in names {
        let dir = root.join(name);
        if dir.is_dir() {
            result.existing_dirs += 1;
        } else {
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("创建角色目录「{name}」失败: {e}"))?;
            result.created_dirs += 1;
        }
        // 用户已有封面（任意被扫描识别的图片）时不写入随包缩略图
        if !crate::scan::find_cover(&dir).is_empty() {
            continue;
        }
        let Some(bytes) = load_cover(name) else { continue };
        let target = dir.join("_cover.webp");
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut file) => {
                use std::io::Write;
                if file.write_all(&bytes).is_ok() {
                    result.covers_written += 1;
                } else {
                    drop(file);
                    let _ = std::fs::remove_file(&target);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => (),
        }
    }
    Ok(result)
}

/// 在 mods_path 下按固化名单检查角色文件夹：存在则直接读取（保留），缺失则创建。
/// 返回 (新建数, 已存在数)。路径不含 mods 或该游戏无固化名单时返回 (0, 0)。
pub fn ensure_character_dirs(game_id: &str, mods_path: &str) -> Result<(usize, usize), String> {
    let result = sync_builtin_characters(game_id, mods_path, |_| None)?;
    Ok((result.created_dirs, result.existing_dirs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_names_cover_five_games() {
        for id in ["endfield", "starrail", "wuthering", "zenless", "GenshinImpact"] {
            let names = builtin_names(id).unwrap();
            assert!(names.len() > 20, "{id} 角色数异常: {}", names.len());
            assert!(names.iter().all(|n| !n.is_empty()), "{id} 有空角色名");
        }
        let wu = builtin_names("wuthering").unwrap();
        assert_eq!(wu.len(), 69, "鸣潮内置角色应为 69 个");
        for name in ["安娜", "景燃", "莉莉", "西格莉卡", "露希尔", "心", "锁暝"] {
            assert!(wu.contains(&name), "鸣潮缺少角色 {name}");
        }
        assert!(!wu.contains(&"希格莉卡"), "希格莉卡已更正为西格莉卡");
        assert!(builtin_names("unknown_game").is_none());
    }

    #[test]
    fn sync_fills_missing_roles_and_covers_without_touching_user_content() -> Result<(), Box<dyn std::error::Error>> {
        let base = std::env::temp_dir().join(format!("imm_sync_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mods = base.join("Wuthering Waves").join("Mods");
        // 用户自建的角色目录与封面
        std::fs::create_dir_all(mods.join("安娜"))?;
        std::fs::write(mods.join("安娜").join("_cover.png"), b"user-cover")?;
        std::fs::create_dir_all(mods.join("心"))?;
        std::fs::create_dir_all(mods.join("用户自建"))?;

        let names = builtin_names("wuthering").unwrap();
        let load = |name: &str| Some(format!("cover-{name}").into_bytes());
        let result = sync_builtin_characters("wuthering", &mods.to_string_lossy(), load)?;
        assert_eq!(result.existing_dirs, 2, "安娜、心已存在");
        assert_eq!(result.created_dirs, names.len() - 2);
        assert_eq!(result.covers_written, names.len() - 1, "只有已有用户封面的安娜跳过");
        assert_eq!(std::fs::read(mods.join("安娜").join("_cover.png"))?, b"user-cover");
        assert!(!mods.join("安娜").join("_cover.webp").exists(), "用户已有封面时不应再写入随包封面");
        assert_eq!(std::fs::read(mods.join("心").join("_cover.webp"))?, "cover-心".as_bytes());
        assert!(mods.join("用户自建").is_dir(), "用户自建角色目录应保留");
        for name in names {
            assert!(mods.join(name).is_dir(), "缺少角色目录 {name}");
        }

        // 再次执行：幂等，不再创建目录或写封面
        let again = sync_builtin_characters("wuthering", &mods.to_string_lossy(), load)?;
        assert_eq!(again, BuiltinSyncResult { created_dirs: 0, existing_dirs: names.len(), covers_written: 0 });

        // 自定义游戏 / 异环不动作
        let custom = base.join("Custom").join("Mods");
        assert_eq!(
            sync_builtin_characters("my_custom_game", &custom.to_string_lossy(), load)?,
            BuiltinSyncResult::default()
        );
        assert!(!custom.exists());
        let never = base.join("Never").join("Mods");
        assert_eq!(
            sync_builtin_characters("neverness", &never.to_string_lossy(), load)?,
            BuiltinSyncResult::default()
        );
        assert!(!never.exists());

        // 无随包封面的游戏：只补目录，不写封面
        let genshin = base.join("Genshin").join("Mods");
        let rg = sync_builtin_characters("GenshinImpact", &genshin.to_string_lossy(), |_| None)?;
        assert_eq!(rg.created_dirs, builtin_names("GenshinImpact").unwrap().len());
        assert_eq!(rg.covers_written, 0);

        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn neverness_names_do_not_create_xxmi_directories() {
        let names = builtin_names("neverness").unwrap();
        assert_eq!(names.len(), 34);
        assert!(names.contains(&"赤子"));
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Mods");
        assert_eq!(ensure_character_dirs("neverness", &path.to_string_lossy()).unwrap(), (0, 0));
        assert!(!path.exists());
    }

    #[test]
    fn ensure_character_dirs_creates_only_for_mods_path() {
        let base = std::env::temp_dir().join(format!("imm_chars_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        // 路径不含 mods → 不创建任何目录
        let plain = base.join("PlainGame").join("Data");
        let (c, e) = ensure_character_dirs("endfield", &plain.to_string_lossy()).unwrap();
        assert_eq!((c, e), (0, 0));
        assert!(!plain.exists());

        // 路径含 mods → 按固化名单创建
        let mods = base.join("SomeGame").join("Mods");
        let (c, e) = ensure_character_dirs("endfield", &mods.to_string_lossy()).unwrap();
        let expected = builtin_names("endfield").unwrap().len();
        assert_eq!((c, e), (expected, 0));
        assert!(mods.join("伊冯").is_dir());
        assert!(mods.join("UI").is_dir());

        // 再次调用 → 全部已存在，不重复创建
        let (c2, e2) = ensure_character_dirs("endfield", &mods.to_string_lossy()).unwrap();
        assert_eq!((c2, e2), (0, expected));

        // 自定义游戏（无固化名单）→ 不创建
        let mods2 = base.join("CustomGame").join("mods");
        let (c3, e3) = ensure_character_dirs("my_custom_game", &mods2.to_string_lossy()).unwrap();
        assert_eq!((c3, e3), (0, 0));

        let _ = std::fs::remove_dir_all(&base);
    }
}

