import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { open, confirm, message } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { BUILTIN_COVERS } from "./builtinCovers";
import "./App.css";

type ModEntry = {
  name: string;
  character: string;
  folder_name: string;
  enabled: boolean;
  rel_path: string;
  has_cover: boolean;
  cover: string;
  /** 目录修改时间（Unix 秒） */
  modified: number;
  /** 生效目录存在同名冲突项（EFF） */
  conflict?: boolean;
  /** 所属加载器："xxmi"（缺省）或 "eff" */
  loader?: "xxmi" | "eff";
  /** 封面基础路径（EFF 仓库；为空表示当前游戏 Mods 路径） */
  base_path?: string | null;
  /** 内容特征疑似错放在此加载器（如 XXMI 目录里的 EFF Mod 标记 "eff"） */
  suspect?: string | null;
};

type CharacterGroup = {
  name: string;
  mods: ModEntry[];
  cover: string;
  enabled_count: number;
  total_count: number;
  /** 角色名全拼（小写，后端生成） */
  pinyin: string;
  /** 角色名拼音首字母（后端生成） */
  pinyin_initials: string;
};

type Preset = {
  name: string;
  enabled_mods: string[];
  created_at: string;
};

/** 角色皮肤分类（外观分区） */
type CharacterSection = {
  id: string;
  character: string;
  name: string;
  created_at: string;
};

/** QAQM 内置的官方皮肤定义 */
type OfficialSkin = {
  sectionId: string;
  nameZh: string;
  nameEn: string;
  image: string;
};

/** Mod 快捷键（解析自 mod.ini 的 [Key*] 段） */
type ModHotkey = {
  section: string;
  description: string;
  keys: string[];
  raw: string;
};

/** 拖拽导入候选 */
type ImportCandidate = {
  path: string;
  name: string;
  character: string;
  size: number;
  /** 内容特征疑似 EFF Mod */
  looks_eff?: boolean;
  /** 从内容识别出的 EFF 角色 */
  eff_character?: string;
};

/** 整合包里的单个条目（mod 目录或角色目录下的散文件） */
type PackEntry = {
  name: string;
  kind: string;
  conflict: boolean;
  disabled: boolean;
};

type PackCharacter = {
  name: string;
  exists: boolean;
  entries: PackEntry[];
  mod_count: number;
};

/** 一个可能的「Mods 层」 */
type PackCandidate = {
  path: string;
  depth: number;
  named_mods: boolean;
  character_count: number;
  mod_count: number;
  matched: number;
  label: string;
};

type ModpackInfo = {
  source: string;
  mods_root: string;
  temp_dir: string | null;
  mods_path: string;
  candidates: PackCandidate[];
  characters: PackCharacter[];
  character_count: number;
  mod_count: number;
  conflict_count: number;
  loose_file_count: number;
};

type ModpackResult = {
  installed: number;
  skipped: number;
  failed: { name: string; error: string }[];
  characters: number;
  mods: number;
  replaced: number;
};

/** 内置游戏信息 */
type BuiltinGameInfo = {
  id: string;
  name: string;
  mods_path: string;
  added: boolean;
  hidden: boolean;
};

type Game = {
  id: string;
  name: string;
  /** 游戏类型："xxmi"（普通 Mods 目录 + DISABLED_ 前缀）或 "pak"（独立 Mod 仓库 + 目录联接） */
  kind?: string;
  /** Mods 根目录（PAK 游戏为「Mod 仓库」） */
  mods_path: string;
  /** PAK 游戏：Mod 生效目录（PAK 加载器实际读取的目录） */
  pak_active?: string;
  /** PAK 游戏：可选的启动程序（管理器只负责启动用户选择的程序） */
  pak_launcher?: string;
  presets: Preset[];
  /** GameBanana 市场绑定（自定义游戏兜底，0 = 未绑定） */
  gb_game_id?: number;
  gb_category_id?: number;
  /** 游戏程序路径（原版启动） */
  game_path?: string;
  /** XXMI Launcher.exe 路径 */
  launcher_path?: string;
  /** GIML.exe 路径（原神加壳启动器） */
  giml_path?: string;
  /** 启动模式（空 = 原版） */
  launch_mode?: string;
  /** 附加启动参数 */
  launch_args?: string;
  /** EFF（终末地第二加载器）：Mod 仓库路径 */
  eff_repo?: string;
  /** EFF 生效目录（plugin\mods；空 = 自动推断） */
  eff_active?: string;
  /** EFF 首次引导已选择暂不设置 */
  eff_setup_ignored?: boolean;
};

type EffState = {
  supported: boolean;
  configured: boolean;
  repo: string;
  active: string;
  active_auto: boolean;
  junction_enabled: boolean;
  eff_ini: string;
  setup_ignored: boolean;
  unmanaged: string[];
  /** 生效目录中指向 EFF 仓库的目录联接数量 */
  active_links: number;
  /** 当前已安装的 EFF 版本（读取 plugin/eff.dll 版本资源，未检测到为空） */
  eff_version: string;
};

/** 检查 EFF 加载器更新接口的返回结构（check_eff_update 命令） */
type EffUpdateInfo = {
  installedVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseUrl: string;
  downloadUrl: string;
  publishedAt: string;
  notes: string;
};

/** 一键更新 EFF 加载器的返回结构（eff_apply_update 命令） */
type EffApplyResult = {
  updated: boolean;
  installedVersion: string;
  latestVersion: string;
  files: string[];
  keptIni: boolean;
  backup: string;
  message: string;
};

type EffImportAnalysis = {
  name: string;
  character: string;
  looks_eff: boolean;
  looks_xxmi: boolean;
};

type LaunchConfig = {
  game_path: string;
  launcher_path: string;
  giml_path: string;
  configured_game_path: string;
  configured_launcher_path: string;
  configured_giml_path: string;
  launch_mode: string;
  launch_args: string;
  supported_modes: string[];
  importer: string;
};

type NavKey = "characters" | "market" | "presets" | "games" | "personal" | "settings" | "about";

const NAV_ITEMS: { key: NavKey; label: string; icon: string }[] = [
  { key: "characters", label: "角色一览", icon: "👤" },
  { key: "market", label: "Mod 市场", icon: "🛒" },
  { key: "presets", label: "预设配置", icon: "💾" },
  { key: "games", label: "切换游戏", icon: "🎮" },
  { key: "personal", label: "个性化", icon: "🎨" },
  { key: "settings", label: "系统设置", icon: "⚙️" },
  { key: "about", label: "关于", icon: "ℹ️" },
];

/** 启动按钮里的游戏简称（复刻 QAQM 的 shortName） */
function shortGameName(id: string): string {
  return (
    {
      endfield: "终末地",
      starrail: "星穹铁道",
      wuthering: "鸣潮",
      zenless: "绝区零",
      neverness: "异环",
      GenshinImpact: "原神",
    } as Record<string, string>
  )[id] || "游戏";
}

/** 更改仓库 / 生效目录后自动处理联接的结果 */
type PakRelinkOutcome = {
  linked: number;
  removed: number;
  removed_items: string[];
  skipped: string[];
};
type PakPathResult = { path: string; relink: PakRelinkOutcome };

/** 是否为 PAK 类型游戏（独立 Mod 仓库 + 目录联接启停）；旧数据缺 kind 时仅异环按 PAK 处理 */
function gameIsPak(game?: { id: string; kind?: string } | null): boolean {
  if (!game) return false;
  return game.kind === "pak" || (!game.kind && game.id === "neverness");
}

// ===== 主题 =====
type ThemePref = "dark" | "light" | "system";

function systemPrefersDark(): boolean {
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

/** 按偏好设置 <html data-theme>；system 档实时解析系统深浅色 */
function applyThemePref(pref: ThemePref) {
  const effective = pref === "system" ? (systemPrefersDark() ? "dark" : "light") : pref;
  document.documentElement.dataset.theme = effective;
}

function App() {
  const [games, setGames] = useState<Game[]>([]);
  const [activeGameId, setActiveGameId] = useState("");
  const [showNevernessIntro, setShowNevernessIntro] = useState(false);
  useEffect(() => {
    if (activeGameId === "neverness" && localStorage.getItem("emm.neverness.intro_acknowledged") !== "1") setShowNevernessIntro(true);
    else if (activeGameId !== "neverness") setShowNevernessIntro(false);
  }, [activeGameId]);
  const [pakDropped, setPakDropped] = useState<string[]>([]);
  const [modsPath, setModsPath] = useState("");
  const [groups, setGroups] = useState<CharacterGroup[]>([]);
  const [singleMode, setSingleMode] = useState(() => localStorage.getItem("qaqm.singleMode") === "1");
  const [nav, setNav] = useState<NavKey>("characters");
  const [selectedChar, setSelectedChar] = useState<string>("");
  const [presets, setPresets] = useState<Preset[]>([]);
  const [presetName, setPresetName] = useState("");
  const [error, setError] = useState("");
  const [msg, setMsg] = useState("");
  const [busy, setBusy] = useState(false);
  // ===== EFF（终末地第二加载器）=====
  const [effState, setEffState] = useState<EffState | null>(null);
  const [effSetupOpen, setEffSetupOpen] = useState(false);
  const effSetupChecked = useRef(false);
  const junctionResetPrompted = useRef(false);
  /** EFF 加载器更新信息（每次启动后首次到终末地、且已配置 EFF 仓库时自动检查一次） */
  const [effLatest, setEffLatest] = useState<EffUpdateInfo | null>(null);
  const [effUpdate, setEffUpdate] = useState<EffUpdateInfo | null>(null);
  /** 本次启动是否已检查过 EFF 更新：同一次运行只查一次（含启动即为终末地的情况） */
  const effUpdateChecked = useRef(false);
  /** 终末地：设置页目录联接开关写入 eff.ini 进行中 */
  const [effJunctionBusy, setEffJunctionBusy] = useState(false);
  /** 顶栏「检测 EFF 更新」按钮的进行中状态 */
  const [effManualChecking, setEffManualChecking] = useState(false);
  /** 一键更新 EFF 的进行中状态（下载 → 校验 → 备份替换） */
  const [effUpdating, setEffUpdating] = useState(false);
  const [effImport, setEffImport] = useState<{
    path: string;
    name: string;
    character: string;
    looks_eff: boolean;
    looks_xxmi: boolean;
  } | null>(null);
  // 角色卡片宽度（系统设置滑块，120~260px，持久化到 config.json）
  const [cardSize, setCardSize] = useState(() => {
    const v = Number(localStorage.getItem("qaqm.cardSize"));
    return v >= 120 && v <= 260 ? v : 158;
  });
  useEffect(() => {
    invoke<number>("get_card_size")
      .then((v) => {
        if (v >= 120 && v <= 260) {
          setCardSize(v);
          localStorage.setItem("qaqm.cardSize", String(v));
        }
      })
      .catch(() => {});
  }, []);
  function handleCardSizeChange(next: number) {
    const v = Math.max(120, Math.min(260, Math.round(next)));
    setCardSize(v);
    localStorage.setItem("qaqm.cardSize", String(v));
    invoke("set_card_size", { size: v }).catch(() => {});
  }

  // 画廊 Mod 卡片宽度（系统设置滑块，140~320px，持久化到 config.json）
  const [galleryCardSize, setGalleryCardSize] = useState(() => {
    const v = Number(localStorage.getItem("qaqm.galleryCardSize"));
    return v >= 140 && v <= 320 ? v : 200;
  });
  useEffect(() => {
    invoke<number>("get_gallery_card_size")
      .then((v) => {
        if (v >= 140 && v <= 320) {
          setGalleryCardSize(v);
          localStorage.setItem("qaqm.galleryCardSize", String(v));
        }
      })
      .catch(() => {});
  }, []);
  function handleGalleryCardSizeChange(next: number) {
    const v = Math.max(140, Math.min(320, Math.round(next)));
    setGalleryCardSize(v);
    localStorage.setItem("qaqm.galleryCardSize", String(v));
    invoke("set_gallery_card_size", { size: v }).catch(() => {});
  }

  // Mod 市场中央推荐大卡片大小（系统设置滑块，40~100%，等比缩放：宽度变，高度按比例跟随）
  const [marketHeroScale, setMarketHeroScale] = useState(() => {
    const v = Number(localStorage.getItem("qaqm.marketHeroScale"));
    return v >= 40 && v <= 100 ? v : 100;
  });
  useEffect(() => {
    invoke<number>("get_market_hero_scale")
      .then((v) => {
        if (v >= 40 && v <= 100) {
          setMarketHeroScale(v);
          localStorage.setItem("qaqm.marketHeroScale", String(v));
        }
      })
      .catch(() => {});
  }, []);
  function handleMarketHeroScaleChange(next: number) {
    const v = Math.max(40, Math.min(100, Math.round(next)));
    setMarketHeroScale(v);
    localStorage.setItem("qaqm.marketHeroScale", String(v));
    invoke("set_market_hero_scale", { scale: v }).catch(() => {});
  }

  // Mod 市场小卡片宽度（系统设置滑块，150~320px）
  const [marketCardSize, setMarketCardSize] = useState(() => {
    const v = Number(localStorage.getItem("qaqm.marketCardSize"));
    return v >= 150 && v <= 320 ? v : 210;
  });
  useEffect(() => {
    invoke<number>("get_market_card_size")
      .then((v) => {
        if (v >= 150 && v <= 320) {
          setMarketCardSize(v);
          localStorage.setItem("qaqm.marketCardSize", String(v));
        }
      })
      .catch(() => {});
  }, []);
  function handleMarketCardSizeChange(next: number) {
    const v = Math.max(150, Math.min(320, Math.round(next)));
    setMarketCardSize(v);
    localStorage.setItem("qaqm.marketCardSize", String(v));
    invoke("set_market_card_size", { size: v }).catch(() => {});
  }
  const [skinsCatalog, setSkinsCatalog] = useState<Record<string, { characters: any[] }>>({});
  // 市场「仅下载」保存文件夹（空 = 系统默认下载文件夹）
  const [downloadDir, setDownloadDir] = useState("");
  // 全局 XXMI Launcher 路径（所有游戏共用，一次设置）
  const [xxmiPath, setXxmiPath] = useState("");
  // 启动游戏（复刻 QAQM）：当前游戏的启动配置与临时选中的模式
  const [launchConfig, setLaunchConfig] = useState<LaunchConfig | null>(null);
  // 异环（内置 PAK 游戏）沿用 localStorage 中的全局配置（保持旧行为）
  const [nevernessPakRepo, setNevernessPakRepo] = useState(() => localStorage.getItem("emm.pak.repository") || "");
  const [nevernessPakRoot, setNevernessPakRoot] = useState(() => localStorage.getItem("emm.pak.root") || "");
  const [nevernessPakActive, setNevernessPakActive] = useState("");
  const [nevernessPakError, setNevernessPakError] = useState("");
  // 当前激活游戏及其类型；PAK 路径：异环来自 localStorage，自定义 PAK 游戏来自 config.json 的 Game 记录
  const activeGame = games.find((g) => g.id === activeGameId) || null;
  const isNeverness = activeGameId === "neverness";
  const isPak = isNeverness || gameIsPak(activeGame);
  const pakRoot = isNeverness ? nevernessPakRoot : "";
  const pakRepo = isNeverness ? nevernessPakRepo : isPak ? activeGame?.mods_path || "" : "";
  const pakActive = isNeverness ? nevernessPakActive : isPak ? activeGame?.pak_active || "" : "";
  const pakPathError = isNeverness
    ? nevernessPakError
    : isPak && activeGame
      ? !pakRepo ? "尚未设置 Mod 仓库" : !pakActive ? "尚未选择 Mod 生效目录" : ""
      : "";
  const pakMigrationPrompted = useRef(new Set<string>());
  useEffect(() => {
    let current = true;
    setNevernessPakActive(""); setNevernessPakError("");
    if (activeGameId === "neverness" && nevernessPakRoot) invoke<string>("pak_active_path", { gameRoot: nevernessPakRoot }).then((path) => { if (current) setNevernessPakActive(path); }).catch((e) => { if (current) setNevernessPakError(String(e)); });
    return () => { current = false; };
  }, [activeGameId, nevernessPakRoot]);
  useEffect(() => {
    if (activeGameId !== "neverness" || !nevernessPakActive || pakMigrationPrompted.current.has(nevernessPakActive)) return;
    pakMigrationPrompted.current.add(nevernessPakActive);
    void (async () => {
      try {
        if (!await invoke<boolean>("pak_has_unmanaged_pak", { active: nevernessPakActive })) return;
        const proceed = await confirm("游戏生效目录中发现尚未纳管的实体 PAK 文件。是否前往设置，选择或复用 Mod 仓库并检查迁移？迁移前会再次列出文件并要求确认。", { title: "发现旧版 Mod", kind: "info", okLabel: "前往设置", cancelLabel: "稍后处理" });
        if (proceed) setNav("settings");
      } catch (error) { setNevernessPakError(`检查游戏 Mod 目录失败：${String(error)}`); }
    })();
  }, [activeGameId, nevernessPakActive]);
  const [launchMode, setLaunchMode] = useState<string>("");
  const [launching, setLaunching] = useState(false);
  // 全局下载中心：进行中的下载任务（事件驱动，不持久化，退出程序即消失）
  const [dlTasks, setDlTasks] = useState<DlTask[]>([]);
  // 下载中心默认收起（右下角图标）；新任务到达或用户点击时展开
  const [dlCenterMin, setDlCenterMin] = useState(true);
  // 更新检测结果：有新版本的市场安装 Mod（key = rel_path）
  const [updateKeys, setUpdateKeys] = useState<string[]>([]);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const updatesCheckedRef = useRef(false);
  async function checkModUpdates(force = false) {
    if (checkingUpdates) return;
    if (!force && updatesCheckedRef.current) return; // 本次会话只自动检测一次
    setCheckingUpdates(true);
    try {
      const list = await invoke<
        { rel_path: string; gb_mod_id: number; page_url: string; latest_ts: number; installed_at: number }[]
      >("market_check_updates");
      setUpdateKeys(list.map((x) => x.rel_path));
      updatesCheckedRef.current = true;
      if (list.length > 0) {
        setMsg(`检测到 ${list.length} 个 Mod 有新版本`);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setCheckingUpdates(false);
    }
  }
  useEffect(() => {
    let un: (() => void) | undefined;
    listen<{ taskId?: string; filename: string; downloaded: number; total: number | null; cover_error?: string }>(
      "market-dl-progress",
      (ev) => {
        const p = ev.payload;
        const taskId = p.taskId;
        if (p.cover_error) { setError(`Mod 已安装，但预览图未下载或保存成功：${p.cover_error}`); return; }
        if (!taskId) return;
        setDlTasks((prev) => {
          const i = prev.findIndex((x) => x.id === taskId);
          if (i === -1) {
            // 新任务：主动展开下载中心，合并触发时暂存的页面链接
            setDlCenterMin(false);
            const modUrl = pendingTaskUrls.current.get(taskId);
            return [...prev, { id: taskId, filename: p.filename, downloaded: p.downloaded, total: p.total, status: "active", modUrl }];
          }
          const next = [...prev];
          // 终态任务不再被进度事件覆盖
          if (next[i].status !== "active") return prev;
          next[i] = { ...next[i], filename: p.filename, downloaded: p.downloaded, total: p.total };
          return next;
        });
      }
    ).then((fn) => {
      un = fn;
    });
    return () => {
      if (un) un();
    };
  }, []);
  function cancelDlTask(taskId: string) {
    invoke("cancel_market_download", { taskId }).catch((e) => {
      console.warn("[dl] cancel failed", taskId, String(e));
    });
  }
  function removeDlTask(taskId: string) {
    setDlTasks((prev) => prev.filter((t) => t.id !== taskId));
  }
  // 触发下载时先暂存 GameBanana 页面链接（任务注册事件稍后才到，届时合并）
  const pendingTaskUrls = useRef(new Map<string, string>());
  /** 触发下载时登记任务对应的 GameBanana 页面链接 */
  function registerTaskUrl(taskId: string, modUrl: string) {
    pendingTaskUrls.current.set(taskId, modUrl);
    // 任务可能已注册（事件先到的情况），就地合并
    setDlTasks((prev) => prev.map((t) => (t.id === taskId ? { ...t, modUrl } : t)));
  }
  useEffect(() => {
    invoke<string>("get_download_dir")
      .then((d) => setDownloadDir(d || ""))
      .catch(() => {});
    invoke<string>("get_xxmi_launcher_path")
      .then((p) => setXxmiPath(p || ""))
      .catch(() => {});
  }, []);
  async function handleChangeDownloadDir() {
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      await invoke("set_download_dir", { path: picked });
      setDownloadDir(picked);
      setMsg("下载文件夹已更新");
    } catch (e) {
      setError(String(e));
    }
  }
  /** 更改全局 XXMI Launcher 路径（所有游戏共用） */
  async function handleChangeXxmiPath() {
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "程序", extensions: ["exe"] }],
      });
      if (typeof picked !== "string") return;
      await invoke("set_xxmi_launcher_path", { path: picked });
      setXxmiPath(picked);
      setMsg("XXMI 启动器路径已更新（对所有游戏生效）");
    } catch (e) {
      setError(String(e));
    }
  }

  /** 更改「当前激活游戏」的 Mods 路径（系统设置 → 当前游戏） */
  async function handleChangeModsPath() {
    const game = games.find((g) => g.id === activeGameId);
    if (!game) {
      setError("尚未选择游戏");
      return;
    }
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      await invoke("set_game_mods_path", {
        id: game.id,
        name: game.name,
        modsPath: picked,
      });
      setMsg("Mods 路径已更新");
      await refreshGames();
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  /** 切换启动模式：再次点击同一模式则取消（回到原版），复刻 QAQM；选择结果按游戏记住 */
  async function toggleLaunchMode(mode: string) {
    const next = launchMode === mode ? "" : mode;
    setLaunchMode(next);
    if (!activeGameId) return;
    const cfg = launchConfig;
    const g = games.find((x) => x.id === activeGameId);
    if (!cfg && !g) return;
    try {
      // 只改 launch_mode，路径/参数沿用已有值，避免覆盖用户在设置页配置的路径
      await invoke("set_launch_config", {
        id: activeGameId,
        gamePath: cfg?.configured_game_path ?? g?.game_path ?? "",
        launcherPath: cfg?.configured_launcher_path ?? g?.launcher_path ?? "",
        gimlPath: cfg?.configured_giml_path ?? g?.giml_path ?? "",
        launchMode: next,
        launchArgs: cfg?.launch_args ?? g?.launch_args ?? "",
      });
      setLaunchConfig((prev) => (prev ? { ...prev, launch_mode: next } : prev));
      setGames((prev) =>
        prev.map((x) => (x.id === activeGameId ? { ...x, launch_mode: next } : x))
      );
    } catch (e) {
      setError(`保存启动模式失败：${String(e)}`);
    }
  }

  /** 启动游戏（复刻 QAQM 的 launch-game） */
  async function handleLaunch() {
    if (launching) return;
    if (!activeGameId) {
      setError("尚未选择游戏");
      return;
    }
    setLaunching(true);
    setError("");
    try {
      if (isNeverness) {
        await invoke("launch_aurora", { path: localStorage.getItem("emm.neverness.aurora_launcher") || "" });
        setMsg("已请求启动 Aurora；游戏启动由 Aurora 负责");
      } else if (isPak) {
        const launcher = activeGame?.pak_launcher || "";
        if (!launcher) throw new Error("尚未选择启动程序，请先在系统设置或左侧栏选择");
        await invoke("launch_program", { path: launcher });
        setMsg(`已请求启动：${launcher.split(/[\\/]/).pop() || launcher}`);
      } else {
        await invoke("launch_game", { id: activeGameId, launchMode });
        setMsg(launchMode ? `正在启动（${launchMode}）` : "正在原版启动游戏");
      }
    } catch (e) {
      setError(`启动失败：${String(e)}`);
    } finally {
      setLaunching(false);
    }
  }

  /** 保存启动路径/模式/参数（系统设置） */
  async function handleSaveLaunchConfig(patch: {
    game_path?: string;
    launcher_path?: string;
    giml_path?: string;
    launch_mode?: string;
    launch_args?: string;
  }) {
    try {
      const cur = launchConfig;
      await invoke("set_launch_config", {
        id: activeGameId,
        gamePath: patch.game_path ?? cur?.configured_game_path ?? "",
        launcherPath: patch.launcher_path ?? cur?.configured_launcher_path ?? "",
        gimlPath: patch.giml_path ?? cur?.configured_giml_path ?? "",
        launchMode: patch.launch_mode ?? cur?.launch_mode ?? "",
        launchArgs: patch.launch_args ?? cur?.launch_args ?? "",
      });
      await refreshLaunchConfig();
      setMsg("启动设置已保存");
    } catch (e) {
      setError(String(e));
    }
  }

  const [dragActive, setDragActive] = useState(false);
  // 退出确认弹窗（点窗口关闭按钮时由后端事件触发）
  const [confirmExit, setConfirmExit] = useState(false);
  // 主题：启动时恢复偏好（深色/浅色/跟随系统），存 localStorage
  useEffect(() => {
    let saved = localStorage.getItem("emm-theme-pref") as ThemePref | null;
    if (!saved) {
      // 兼容旧版只存深/浅的键
      const legacy = localStorage.getItem("emm-theme");
      saved = legacy === "light" || legacy === "dark" ? legacy : "system";
    }
    if (saved !== "dark" && saved !== "light" && saved !== "system") saved = "system";
    localStorage.setItem("emm-theme-pref", saved);
    localStorage.removeItem("emm-theme");
    applyThemePref(saved);
    // 跟随系统档：系统切换深浅色时实时跟随
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => {
      const cur = (localStorage.getItem("emm-theme-pref") as ThemePref) || "system";
      if (cur === "system") applyThemePref("system");
    };
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  // 启动时自动检查更新：发现新版则弹窗提示；失败时用底部提示窗告知（不弹窗打扰）
  const [startupUpdate, setStartupUpdate] = useState<AppUpdateInfo | null>(null);
  useEffect(() => {
    const t = window.setTimeout(() => {
      invoke<AppUpdateInfo>("check_app_update")
        .then((u) => {
          if (u?.hasUpdate) setStartupUpdate(u);
        })
        .catch((e) => {
          setError(`检查更新失败（已跳过）：${String(e)}`);
        });
    }, 1200);
    return () => window.clearTimeout(t);
  }, []);
  const [importCandidates, setImportCandidates] = useState<ImportCandidate[] | null>(null);
  // 整合包导入弹窗
  const [packOpen, setPackOpen] = useState(false);

  const gamesRevision = useRef(0);
  const refreshRevision = useRef(0);
  const activeGameRef = useRef("");
  const singleModeSaving = useRef(false);
  const modTogglePending = useRef(false);

  async function refreshGames() {
    const version = ++gamesRevision.current;
    const [gs, active] = await Promise.all([
      invoke<Game[]>("list_games"),
      invoke<string>("get_active_game_id"),
    ]);
    if (version !== gamesRevision.current) return;
    if (activeGameRef.current !== active) {
      activeGameRef.current = active;
      refreshRevision.current++;
      setSelectedChar("");
      setGroups([]);
      setModsPath("");
      setPresets([]);
      setUpdateKeys([]);
      updatesCheckedRef.current = false;
    }
    setGames(gs);
    setActiveGameId(active);
  }

  /** 加载当前游戏的启动配置（路径 + 支持的模式 + 当前模式） */
  async function refreshLaunchConfig() {
    if (!activeGameId) {
      setLaunchConfig(null);
      setLaunchMode("");
      return;
    }
    try {
      const cfg = await invoke<LaunchConfig>("get_launch_config", { id: activeGameId });
      setLaunchConfig(cfg);
      setLaunchMode(cfg.launch_mode || "");
    } catch {
      setLaunchConfig(null);
      setLaunchMode("");
    }
  }

  /**
   * skipOverlayNotify: 收到悬浮窗通知而触发的刷新不再反向通知悬浮窗。
   * 否则主窗口通知 → 悬浮窗（Any 监听器连定向事件也收到）→ 主窗口再通知 → 死循环。
   */
  async function refresh(skipOverlayNotify = false) {
    const version = ++refreshRevision.current;
    try {
      const [active, rawPath, gameList] = await Promise.all([
        invoke<string>("get_active_game_id"),
        invoke<string>("get_mods_path"),
        invoke<Game[]>("list_games"),
      ]);
      const activeInfo = gameList.find((g) => g.id === active) || null;
      // PAK 游戏的 mods_path 是「Mod 仓库」，不是 XXMI 结构，不能按角色/Mod 扫描
      const path = gameIsPak(activeInfo) ? "" : rawPath;
      const [gs, ps, single] = await Promise.all([
        path ? invoke<CharacterGroup[]>("scan") : Promise.resolve([]),
        invoke<Preset[]>("list_presets"),
        invoke<boolean>("get_single_mode"),
      ]);
      const [currentActive, currentPath] = await Promise.all([
        invoke<string>("get_active_game_id"),
        invoke<string>("get_mods_path"),
      ]);
      if (version !== refreshRevision.current) return;
      if (active !== currentActive || rawPath !== currentPath || active !== activeGameRef.current) {
        await refreshGames();
        await refresh(skipOverlayNotify);
        return;
      }
      setModsPath(path);
      setGroups(gs);
      if (!path) setSelectedChar("");
      setPresets(ps);
      setSingleMode(single);
      localStorage.setItem("qaqm.singleMode", single ? "1" : "0");
      if (active === "endfield") {
        try {
          const st = await invoke<EffState>("eff_get_state", { id: "endfield" });
          setEffState(st);
        } catch {
          /* 忽略 EFF 状态读取失败 */
        }
      }
      if (!skipOverlayNotify) {
        void invoke("notify_overlay_state_changed").catch((e) => console.warn("通知悬浮窗失败", e));
      }
    } catch (e) {
      if (version === refreshRevision.current) setError(String(e));
    }
  }

  useEffect(() => {
    (async () => {
      try {
        await refreshGames();
        await refresh();
        // 所有版本首次打开：若尚未配置 EFF 仓库且未选择「暂不设置」，弹窗提示（仅提示一次，直到用户选择）
        if (!effSetupChecked.current) {
          effSetupChecked.current = true;
          try {
            const st = await invoke<EffState>("eff_get_state", { id: "endfield" });
            setEffState(st);
            if (st.supported && !st.configured && !st.setup_ignored) setEffSetupOpen(true);
          } catch {
            /* 尚未有终末地记录时忽略 */
          }
        }
      } catch (e) {
        setError(String(e));
      }
    })();
  }, []);

  // 切到终末地时刷新 EFF 状态；已配置仓库且从未看过 EFF 须知的老用户，补弹一次须知
  useEffect(() => {
    if (activeGameId !== "endfield") return;
    void (async () => {
      const st = await refreshEffState();
      if (st?.configured) {
        openEffNotesOnce();
        // 本次启动后首次切到终末地（含启动时就在终末地）且已配置 EFF 仓库时，检查一次 EFF 加载器更新
        void checkEffUpdate();
      }
      // EFF 更新可能重置 eff.ini：联接还在但 allow_mod_junctions 被关掉时提示重新开启
      if (
        st &&
        st.configured &&
        !st.junction_enabled &&
        st.active_links > 0 &&
        !junctionResetPrompted.current
      ) {
        junctionResetPrompted.current = true;
        const ok = await confirm(
          `检测到 EFF 的目录联接功能已关闭（plugin\\eff.ini 中 allow_mod_junctions=false，常见于更新 EFF 后配置文件被重置）。\n\n生效目录中现有 ${st.active_links} 个指向 EFF 仓库的目录联接，关闭期间 EFF 不会加载它们。\n\n是否允许管理器重新把 allow_mod_junctions 设为 true？修改后在游戏内按 F10 或重启游戏生效。`,
          { title: "目录联接功能被关闭", kind: "warning", okLabel: "重新开启", cancelLabel: "暂不开启" },
        );
        if (!ok) {
          setMsg("目录联接未开启：EFF 不会加载仓库中的 Mod，可在「系统设置 → EFF 模组」重新开启");
          return;
        }
        try {
          const next = await invoke<EffState>("eff_enable_junctions", { id: "endfield" });
          setEffState(next);
          setMsg("已重新开启 EFF 目录联接（游戏内按 F10 或重启后生效）");
        } catch (e) {
          setError(`写入 eff.ini 失败：${String(e)}`);
        }
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeGameId]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    let lastFocusRefreshAt = 0;
    const onRefresh = () => {
      refreshRevision.current++;
      void refreshGames().then(() => refresh(true)).catch((e) => { if (!cancelled) setError(String(e)); });
    };
    const onFocusRefresh = () => {
      const now = Date.now();
      if (now - lastFocusRefreshAt < 2500) return;
      lastFocusRefreshAt = now;
      onRefresh();
    };
    // 作用域限定监听：只接收显式发给主窗口的事件，悬浮窗发给自己的通知不会到达这里
    void getCurrentWebviewWindow().listen("overlay-state-changed", onRefresh).then((un) => {
      if (cancelled) un();
      else unlisten = un;
    }).catch((e) => { if (!cancelled) setError(String(e)); });
    window.addEventListener("focus", onFocusRefresh);
    return () => {
      cancelled = true;
      unlisten?.();
      window.removeEventListener("focus", onFocusRefresh);
    };
  }, []);

  // 切换游戏后刷新启动配置（activeGameId 变更驱动）
  useEffect(() => {
    let cancelled = false;
    setLaunchConfig(null);
    setLaunchMode("");
    if (activeGameId) {
      void invoke<LaunchConfig>("get_launch_config", { id: activeGameId }).then((cfg) => {
        if (!cancelled && activeGameRef.current === activeGameId) {
          setLaunchConfig(cfg);
          setLaunchMode(cfg.launch_mode || "");
        }
      }).catch(() => {});
    }
    return () => { cancelled = true; };
  }, [activeGameId]);

  // 加载内置皮肤目录（QAQM 迁移数据）
  useEffect(() => {
    fetch("/qaqm-skins/skins-catalog.json")
      .then((r) => (r.ok ? r.json() : {}))
      .then((d) => setSkinsCatalog(d || {}))
      .catch(() => setSkinsCatalog({}));
  }, []);

  // 点窗口关闭按钮：后端拦下 CloseRequested 并发事件，由前端二次确认
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen("request-exit", () => setConfirmExit(true))
      .then((un) => {
        if (cancelled) un();
        else unlisten = un;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  // 提权自检：以管理员权限运行时，Windows(UIPI) 会静默阻止把文件拖进窗口
  useEffect(() => {
    invoke<boolean>("is_elevated")
      .then((elevated) => {
        if (elevated) {
          setMsg(
            "当前以管理员权限运行，Windows 会阻止把文件拖进窗口。拖拽导入请以普通权限重新打开程序，或改用「批量导入」按钮。",
          );
        }
      })
      .catch(() => {});
  }, []);

  // 拖拽导入：监听窗口级拖放事件
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      try {
        const win = getCurrentWindow();
        const un = await win.onDragDropEvent((event) => {
          const p = event.payload;
          if (p.type === "enter" || p.type === "over") {
            setDragActive(true);
          } else if (p.type === "drop") {
            setDragActive(false);
            const paths = p.paths || [];
            if (paths.length > 0) {
              if (isPak) {
                setNav("characters"); setPakDropped(paths); return;
              }
              invoke<ImportCandidate[]>("analyze_imports", { paths })
                .then((list) => {
                  if (list.length === 0) {
                    setError("未识别到可导入的内容（支持 zip / rar / 7z 压缩包，或 mod 文件夹）");
                  } else {
                    setImportCandidates(list);
                  }
                })
                .catch((e) => setError(String(e)));
            }
          } else {
            setDragActive(false);
          }
        });
        if (cancelled) un();
        else unlisten = un;
      } catch {
        /* 忽略 */
      }
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [activeGameId, isPak]);

  // 窗口尺寸已统一由 Rust 端（config.json）保存与恢复，此处不再重复读写 localStorage。

  async function handleSwitchGame(id: string) {
    setError("");
    gamesRevision.current++;
    refreshRevision.current++;
    try {
      await invoke("set_active_game", { id });
      // 直接就地切到新游戏并做一次刷新，避免再走一轮 refreshGames 的重复 IPC
      activeGameRef.current = id;
      setActiveGameId(id);
      setSelectedChar("");
      // 更新检测结果随游戏重置（每游戏独立的安装来源记录）
      setUpdateKeys([]);
      updatesCheckedRef.current = false;
      // 先清空旧游戏数据，避免刷新间隙闪现上一游戏角色（配合 CharactersView 的 key 强制重挂载）
      setGroups([]);
      setPresets([]);
      setModsPath("");
      await refresh(true);
      // 切换游戏影响悬浮窗的全部角色列表：显式主动刷新悬浮窗
      void invoke("notify_overlay_state_changed").catch(() => {});
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleAddGame() {
    setError("");
    setMsg("");
    try {
      const picked = await open({ directory: true });
      if (typeof picked === "string") {
        await invoke("add_game", { modsPath: picked });
        setMsg("游戏已添加");
        await refreshGames();
        await refresh();
      }
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleRemoveGame(id: string) {
    if (!id) return;
    setError("");
    try {
      await invoke("remove_game", { id });
      setMsg("游戏已移除");
      await refreshGames();
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  /** 添加 PAK 游戏后：切到新游戏并前往系统设置选择 Mod 生效目录 */
  async function handlePakGameAdded(gameId: string) {
    await handleSwitchGame(gameId);
    setNav("settings");
    setMsg("游戏已添加，请在下方选择 Mod 生效目录");
  }

  /** 汇报更改仓库/生效目录后的联接自动处理结果（有未能自动处理的项时用错误提示样式） */
  function reportPakRelink(prefix: string, relink: PakRelinkOutcome) {
    const counts: string[] = [];
    if (relink.linked) counts.push(`已自动迁移/重连 ${relink.linked} 个联接`);
    if (relink.removed) counts.push(`已移除 ${relink.removed} 个联接`);
    const lines = [counts.length ? `${prefix}（${counts.join("，")}）` : prefix];
    if (relink.removed_items.length) lines.push(`以下 Mod 在新仓库中不存在，对应联接已移除：\n${relink.removed_items.join("\n")}`);
    if (relink.skipped.length) lines.push(`未自动处理（请手动检查）：\n${relink.skipped.join("\n")}`);
    const text = lines.join("\n\n");
    if (relink.skipped.length) setError(text);
    else setMsg(text);
  }

  /** 自定义 PAK 游戏：选择/更改 Mod 生效目录（旧目录中指向仓库的联接会自动迁移到新目录） */
  async function handleChangePakActiveDir() {
    if (!activeGame || !isPak || isNeverness) return;
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      const result = await invoke<PakPathResult>("set_pak_game_active", { id: activeGame.id, active: picked });
      await refreshGames();
      reportPakRelink("Mod 生效目录已更新", result.relink);
    } catch (e) {
      setError(String(e));
    }
  }

  /** 自定义 PAK 游戏：更改 Mod 仓库（生效目录中指向旧仓库的联接会自动重连到新仓库） */
  async function handleChangePakRepo() {
    if (!activeGame || !isPak || isNeverness) return;
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      const result = await invoke<PakPathResult>("set_pak_game_repo", { id: activeGame.id, repo: picked });
      await refreshGames();
      reportPakRelink("Mod 仓库已更新", result.relink);
    } catch (e) {
      setError(String(e));
    }
  }

  /** 自定义 PAK 游戏：选择启动程序（管理器只负责启动用户选择的程序） */
  async function handleSelectPakLauncher() {
    if (!activeGame || !isPak || isNeverness) return;
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "启动程序", extensions: ["exe", "bat", "cmd", "lnk"] }],
      });
      if (typeof picked !== "string") return;
      await invoke("set_pak_game_launcher", { id: activeGame.id, path: picked });
      await refreshGames();
      setMsg("启动程序已设置");
    } catch (e) {
      setError(String(e));
    }
  }

  /** 自定义 PAK 游戏：清除已设置的启动程序 */
  async function handleClearPakLauncher() {
    if (!activeGame || !isPak || isNeverness) return;
    try {
      await invoke("set_pak_game_launcher", { id: activeGame.id, path: "" });
      await refreshGames();
      setMsg("启动程序已清除");
    } catch (e) {
      setError(String(e));
    }
  }

  // ===== EFF（终末地第二加载器）操作 =====
  async function refreshEffState() {
    try {
      const st = await invoke<EffState>("eff_get_state", { id: "endfield" });
      setEffState(st);
      return st;
    } catch {
      return null;
    }
  }

  /** 检查 EFF 加载器更新：已装版本来自 plugin/eff.dll，最新版来自 GitHub（ssice-a/EFF）。
   *  每次启动只检查一次（启动即为终末地则自动触发，否则在首次切到终末地时触发）；
   *  同一组「已装版本 → 最新版本」只弹窗提醒一次；检测失败时用底部提示窗告知（与管理器更新检测一致）。 */
  async function checkEffUpdate() {
    if (effUpdateChecked.current) return;
    effUpdateChecked.current = true;
    try {
      const info = await invoke<EffUpdateInfo>("check_eff_update", { id: "endfield" });
      setEffLatest(info);
      if (!info.hasUpdate) return;
      const key = `${info.installedVersion}->${info.latestVersion}`;
      let dismissed = false;
      try {
        dismissed = localStorage.getItem("emm.eff.update_dismissed") === key;
      } catch {
        /* localStorage 不可用时按未提醒过处理 */
      }
      if (!dismissed) setEffUpdate(info);
    } catch (e) {
      setError(`检查更新失败（已跳过）：${String(e)}`);
    }
  }

  /** 关闭 EFF 更新弹窗并记住这组版本，不再重复提醒 */
  function dismissEffUpdate() {
    if (effUpdate) {
      try {
        localStorage.setItem(
          "emm.eff.update_dismissed",
          `${effUpdate.installedVersion}->${effUpdate.latestVersion}`,
        );
      } catch {
        /* ignore */
      }
    }
    setEffUpdate(null);
  }

  /** 顶栏「检测 EFF 更新」按钮：用户主动触发的兜底检测，不受自动检测的一次性守卫与「稍后再说」标记限制 */
  async function handleEffUpdateCheck() {
    if (effManualChecking) return;
    setEffManualChecking(true);
    try {
      const info = await invoke<EffUpdateInfo>("check_eff_update", { id: "endfield" });
      setEffLatest(info);
      if (info.hasUpdate) {
        // 主动检测：无论之前是否点过「稍后再说」，都弹窗告知
        setEffUpdate(info);
      } else if (!info.installedVersion) {
        setMsg(`未检测到已安装的 EFF 版本，最新版本为 v${info.latestVersion}`);
      } else {
        setMsg(`EFF 已是最新版本（v${info.installedVersion}）`);
      }
    } catch (e) {
      setError(`检查 EFF 更新失败：${String(e)}`);
    } finally {
      setEffManualChecking(false);
    }
  }

  /** 一键更新 EFF 加载器：后端下载最新 dll 包、校验版本、备份旧文件后替换（保留 eff.ini 与 Mods） */
  async function handleEffApplyUpdate() {
    if (effUpdating) return;
    setError("");
    setMsg("");
    setEffUpdating(true);
    try {
      const res = await invoke<EffApplyResult>("eff_apply_update", { id: "endfield" });
      await refreshEffState();
      setEffLatest((prev) =>
        prev
          ? {
              ...prev,
              installedVersion: res.installedVersion,
              latestVersion: res.latestVersion,
              hasUpdate: false,
            }
          : prev,
      );
      setEffUpdate(null);
      try {
        // 已更新完，旧的「已提醒」标记不再需要
        localStorage.removeItem("emm.eff.update_dismissed");
      } catch {
        /* ignore */
      }
      setMsg(res.message);
    } catch (e) {
      setError(`更新 EFF 失败：${String(e)}`);
    } finally {
      setEffUpdating(false);
    }
  }

  /** 主动展示 EFF 须知悬浮窗：终身一次（弹出即写标记，之后靠顶栏按钮手动查看）。
   *  用户在须知窗口勾选「不再自动提示」后（emm.eff.notes_dismiss_auto），永远不再自动弹出。 */
  function openEffNotesOnce() {
    let shown = false;
    try {
      if (localStorage.getItem("emm.eff.notes_dismiss_auto") === "1") return;
      shown = localStorage.getItem("emm.eff.notes_shown") === "1";
      if (!shown) localStorage.setItem("emm.eff.notes_shown", "1");
    } catch {
      /* localStorage 不可用时按未展示处理，弹窗本身不依赖标记 */
    }
    if (shown) return;
    void invoke("eff_open_notes").catch((e) => setError(`打开 EFF 须知失败：${String(e)}`));
  }

  /** 首次引导：用户选择暂不设置 EFF 仓库（之后不再自动弹窗） */
  async function handleEffIgnoreSetup() {
    try {
      const st = await invoke<EffState>("eff_ignore_setup", { id: "endfield" });
      setEffState(st);
    } catch (e) {
      setError(String(e));
    } finally {
      setEffSetupOpen(false);
    }
  }

  /** 迁移生效目录里的实体 EFF Mod 到仓库并原位换成目录联接 */
  async function handleEffMigrate(alreadyConfirmed = false): Promise<void> {
    // 总是重新读取最新 EFF 状态：调用方的 effState 可能是旧渲染闭包（例如刚设置完仓库）
    const st = await refreshEffState();
    if (!st || !st.configured) {
      setError("请先设置 EFF Mod 仓库");
      return;
    }
    if (!alreadyConfirmed) {
      const names = st.unmanaged.length ? `\n${st.unmanaged.join("\n")}` : "";
      const ok = await confirm(
        `将把生效目录中仍是实体文件夹的 EFF Mod 迁移到仓库：「${st.repo}」，并在原位置换成指向仓库的目录联接。${names}\n\n建议先自行备份这些 Mod 文件夹；管理器只移动 Mod 文件夹本身，不会删除它们。迁移后可在游戏内按 F10（或重启）生效。是否继续？`,
        { title: "迁移 EFF Mod", kind: "warning", okLabel: "迁移", cancelLabel: "取消" },
      );
      if (!ok) return;
    }
    try {
      setBusy(true);
      const result = await invoke<{ moved: string[]; skipped: string[] }>("eff_migrate", { id: "endfield" });
      const lines: string[] = [];
      lines.push(result.moved.length ? `已迁移 ${result.moved.length} 个 EFF Mod：\n${result.moved.join("\n")}` : "没有可迁移的 EFF Mod");
      if (result.skipped.length) lines.push(`跳过或失败：\n${result.skipped.join("\n")}`);
      if (result.skipped.length) setError(lines.join("\n\n"));
      else setMsg(lines.join("\n\n"));
      await refreshEffState();
      await refresh(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  /** 选择/更改 EFF Mod 仓库；完成后依次引导开启目录联接与迁移实体 Mod */
  async function handleEffChooseRepo(fromSetupModal = false) {
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      let st = await invoke<EffState>("eff_set_repo", { id: "endfield", repo: picked });
      setEffState(st);
      setMsg("EFF Mod 仓库已设置");
      if (!st.junction_enabled) {
        const enable = await confirm(
          `EFF 需要开启目录联接功能才会识别管理器创建的联接。\n\n是否允许管理器把以下文件中的 allow_mod_junctions 设为 true？\n${st.eff_ini || "plugin\\eff.ini"}\n\n修改前会备份为 eff.ini.emm-backup；此选项为 EFF 官方提供给外部 Mod 管理器的功能。`,
          { title: "开启 EFF 目录联接", kind: "info", okLabel: "允许并开启", cancelLabel: "暂不开启" },
        );
        if (enable) {
          try {
            st = await invoke<EffState>("eff_enable_junctions", { id: "endfield" });
            setEffState(st);
            setMsg("已开启 EFF 目录联接（游戏内按 F10 或重启后生效）");
          } catch (e) {
            setError(`写入 eff.ini 失败：${String(e)}`);
          }
        }
      }
      if (st.unmanaged.length > 0) {
        const goSettings = await confirm(
          `生效目录中发现 ${st.unmanaged.length} 个仍是实体文件夹的 EFF Mod：\n${st.unmanaged.join("\n")}\n\n建议先自行备份这些 Mod 文件夹（管理器只移动 Mod 文件夹本身，不会删除它们）。\n\n前往「系统设置 → EFF 模组」自动迁移到仓库并在原位置换成目录联接；也可以手动把 Mod 文件夹移动到仓库对应角色目录，之后在角色一览中逐个启用（启用时自动建立联接）。`,
          { title: "迁移现有 EFF Mod", kind: "warning", okLabel: "前往系统设置", cancelLabel: "稍后" },
        );
        if (goSettings) {
          setNav("settings");
          setMsg("在「EFF 模组」区块点击「迁移并换成联接」即可自动迁移");
        }
      }
      await refresh(true);
      await refreshEffState();
      // 时机 1：首次配置 EFF 仓库成功后，主动展示一次 EFF 须知
      openEffNotesOnce();
    } catch (e) {
      setError(String(e));
    } finally {
      if (fromSetupModal) setEffSetupOpen(false);
    }
  }

  /** 用户确认后写入 eff.ini 开关目录联接（供设置页开关兜底，如 EFF 更新重置了配置） */
  async function handleEffToggleJunctions(enabled: boolean) {
    if (effJunctionBusy) return;
    const ini = effState?.eff_ini || "plugin\\eff.ini";
    const ok = await confirm(
      enabled
        ? `是否允许管理器把以下文件中的 allow_mod_junctions 设为 true？\n${ini}\n\n修改前会备份为 eff.ini.emm-backup。修改后在游戏内按 F10 或重启游戏生效。`
        : `是否允许管理器把以下文件中的 allow_mod_junctions 设为 false？\n${ini}\n\n修改前会备份为 eff.ini.emm-backup。关闭后 EFF 将不再加载生效目录中由管理器创建的目录联接（联接本身和仓库中的 Mod 文件不会被删除）。修改后在游戏内按 F10 或重启游戏生效。`,
      {
        title: enabled ? "开启 EFF 目录联接" : "关闭 EFF 目录联接",
        kind: enabled ? "info" : "warning",
        okLabel: enabled ? "允许并开启" : "允许并关闭",
        cancelLabel: "取消",
      },
    );
    if (!ok) return;
    setEffJunctionBusy(true);
    try {
      const st = await invoke<EffState>("eff_set_junctions", { id: "endfield", enabled });
      setEffState(st);
      setMsg(
        enabled
          ? "已开启 EFF 目录联接（游戏内按 F10 或重启后生效）"
          : "已关闭 EFF 目录联接（游戏内按 F10 或重启后生效；现有联接与 Mod 文件未改动）",
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setEffJunctionBusy(false);
    }
  }

  /** 手动指定 EFF 生效目录（自动推断不到时使用） */
  async function handleEffChooseActive() {
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      const st = await invoke<EffState>("eff_set_active", { id: "endfield", active: picked });
      setEffState(st);
      setMsg("EFF 生效目录已更新");
      await refresh(true);
    } catch (e) {
      setError(String(e));
    }
  }

  /** 选择 EFF Mod 来源（压缩包或文件夹）并分析：角色识别 + 加载器错配检测 */
  async function handleEffImportPick(mode: "archive" | "folder", defaultCharacter = "") {
    setError("");
    try {
      const picked = mode === "folder"
        ? await open({ directory: true, multiple: false })
        : await open({ multiple: false, filters: [{ name: "EFF Mod 压缩包", extensions: ["zip", "7z", "rar"] }] });
      if (typeof picked !== "string") return;
      const info = await invoke<EffImportAnalysis>("eff_analyze_import", { path: picked });
      setEffImport({
        path: picked,
        name: info.name,
        character: info.character || defaultCharacter || "",
        looks_eff: info.looks_eff,
        looks_xxmi: info.looks_xxmi,
      });
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleEffImportConfirm() {
    if (!effImport) return;
    if (!effImport.character.trim()) {
      setError("请选择该 EFF Mod 所属角色");
      return;
    }
    try {
      setBusy(true);
      const res = await invoke<{ character: string; name: string }>("eff_import", {
        id: "endfield",
        path: effImport.path,
        character: effImport.character,
        name: effImport.name,
      });
      setEffImport(null);
      setMsg(`EFF Mod 已导入并启用：${res.character}/${res.name}`);
      await refresh(true);
      await refreshEffState();
      setSelectedChar(res.character);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  /** 启用 Mod 前的跨加载器冲突提醒（只提醒，不阻止用户继续） */
  async function confirmCrossLoader(m: ModEntry, nextEnabled: boolean): Promise<boolean> {
    if (!nextEnabled || activeGameId !== "endfield") return true;
    const loader = m.loader || "xxmi";
    const otherLoader = loader === "eff" ? "xxmi" : "eff";
    const group = groups.find((g) => g.name === m.character);
    const others = (group?.mods || []).filter(
      (x) => (x.loader || "xxmi") === otherLoader && x.enabled,
    );
    if (others.length === 0) return true;
    const otherLabel = otherLoader === "eff" ? "EFF" : "XXMI";
    return confirm(
      `角色「${m.character}」已启用 ${otherLabel} 的 Mod：\n${others.map((x) => x.name).join("、")}\n\n同一角色同时启用 XXMI 与 EFF 的 Mod 可能导致游戏崩溃。\n是否仍然启用「${m.name}」？`,
      { title: "加载器冲突提醒", kind: "warning", okLabel: "仍然启用", cancelLabel: "取消" },
    );
  }

  async function handleToggle(m: ModEntry) {
    if (modTogglePending.current) return;
    modTogglePending.current = true;
    const gameAtStart = activeGameRef.current;
    const nextEnabled = !m.enabled;
    const loader = m.loader || "xxmi";
    setError("");
    try {
      const allowed = await confirmCrossLoader(m, nextEnabled);
      if (!allowed) return;
      await invoke("toggle_mod", {
        character: m.character,
        modName: m.name,
        enabled: nextEnabled,
        loader,
      });
      if (activeGameRef.current !== gameAtStart) return;
      // 丢弃切换前开始的扫描，避免旧结果覆盖刚刚确认的磁盘状态。
      refreshRevision.current++;
      setGroups((current) => current.map((group) => {
        if (group.name !== m.character) return group;
        const mods = group.mods.map((entry) => {
          const same = loader === "eff"
            ? entry.loader === "eff" && entry.folder_name === m.folder_name
            : (entry.loader || "xxmi") !== "eff" && entry.folder_name === m.folder_name;
          if (!same) return entry;
          return loader === "eff"
            ? { ...entry, enabled: nextEnabled }
            : { ...entry, enabled: nextEnabled, folder_name: nextEnabled ? entry.name : `DISABLED_${entry.name}` };
        });
        return { ...group, mods, enabled_count: mods.filter((entry) => entry.enabled).length };
      }));
      void invoke("notify_overlay_state_changed").catch((e) => console.warn("通知悬浮窗失败", e));
    } catch (e) {
      setError(String(e));
      if (activeGameRef.current === gameAtStart) void refresh();
    } finally {
      modTogglePending.current = false;
    }
  }

  async function handleExclusiveToggle(m: ModEntry) {
    if (modTogglePending.current) return;
    modTogglePending.current = true;
    const gameAtStart = activeGameRef.current;
    const loader = m.loader || "xxmi";
    setError("");
    try {
      const allowed = await confirmCrossLoader(m, true);
      if (!allowed) return;
      const disabled = await invoke<string[]>("enable_mod_exclusive", {
        character: m.character,
        modName: m.name,
        loader,
      });
      if (activeGameRef.current !== gameAtStart) return;
      refreshRevision.current++;
      const disabledNames = new Set(disabled);
      setGroups((current) => current.map((group) => {
        if (group.name !== m.character) return group;
        const mods = group.mods.map((entry) => {
          const entryLoader = entry.loader || "xxmi";
          if (entry.character === m.character && entryLoader === loader && entry.name === m.name && entry.folder_name === m.folder_name) {
            return loader === "eff" ? { ...entry, enabled: true } : { ...entry, enabled: true, folder_name: entry.name };
          }
          if (entry.enabled && entryLoader === loader && disabledNames.has(entry.name)) {
            return loader === "eff" ? { ...entry, enabled: false } : { ...entry, enabled: false, folder_name: `DISABLED_${entry.name}` };
          }
          return entry;
        });
        return { ...group, mods, enabled_count: mods.filter((entry) => entry.enabled).length };
      }));
      void invoke("notify_overlay_state_changed").catch((e) => console.warn("通知悬浮窗失败", e));
    } catch (e) {
      setError(`切换失败：${String(e)}`);
      // 排他操作可能已部分完成，必须重新读取磁盘状态。
      if (activeGameRef.current === gameAtStart) await refresh();
    } finally {
      modTogglePending.current = false;
    }
  }

  async function handleImport() {
    setError("");
    setMsg("");
    const char = selectedChar || groups[0]?.name || "";
    if (!char && groups.length === 0) return;
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "压缩包", extensions: ["zip", "rar", "7z"] }],
      });
      if (typeof picked !== "string") return;
      const list = await invoke<ImportCandidate[]>("analyze_imports", { paths: [picked] });
      if (list.length === 0) {
        setError("未识别到可导入的内容（支持 zip / rar / 7z 压缩包）");
        return;
      }
      setImportCandidates(list.map((it) => ({ ...it, character: char || it.character })));
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleSavePreset() {
    setError("");
    setMsg("");
    if (!presetName.trim()) {
      setError("请输入预设名称");
      return;
    }
    try {
      await invoke("save_preset", { name: presetName.trim() });
      setMsg(`预设「${presetName.trim()}」已保存`);
      setPresetName("");
      const ps = await invoke<Preset[]>("list_presets");
      setPresets(ps);
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleApplyPreset(name: string) {
    setError("");
    const preset = presets.find((p) => p.name === name);
    if (preset && activeGameId === "endfield") {
      // 预设只记录 XXMI Mod：若这些角色当前启用了 EFF Mod，应用后会产生跨加载器并发
      const risky = groups.filter(
        (g) =>
          g.mods.some((m) => m.loader === "eff" && m.enabled) &&
          preset.enabled_mods.some((rp) => rp.startsWith(`${g.name}/`)),
      );
      if (risky.length > 0) {
        const ok = await confirm(
          `应用预设「${name}」会在以下角色启用 XXMI Mod，而他们当前有已启用的 EFF Mod：\n${risky.map((g) => g.name).join("、")}\n\n同一角色同时启用 XXMI 与 EFF 的 Mod 可能导致游戏崩溃。\n是否仍然应用？`,
          { title: "加载器冲突提醒", kind: "warning", okLabel: "仍然应用", cancelLabel: "取消" },
        );
        if (!ok) return;
      }
    }
    try {
      await invoke("apply_preset", { name });
      setMsg(`已应用预设「${name}」`);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleDeletePreset(name: string) {
    try {
      await invoke("delete_preset", { name });
      const ps = await invoke<Preset[]>("list_presets");
      setPresets(ps);
    } catch (e) {
      setError(String(e));
    }
  }

  /** 手动选择压缩包批量导入（与拖拽走同一流程） */
  async function handlePickArchives() {
    setError("");
    try {
      const picked = await open({
        multiple: true,
        filters: [{ name: "压缩包", extensions: ["zip", "rar", "7z"] }],
      });
      const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
      if (paths.length === 0) return;
      const list = await invoke<ImportCandidate[]>("analyze_imports", { paths });
      if (list.length === 0) {
        setError("未识别到可导入的内容（支持 zip / rar / 7z 压缩包，或 mod 文件夹）");
      } else {
        setImportCandidates(list);
      }
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleBatchImport(
    items: { path: string; character: string; name: string; loader?: string }[]
  ) {
    setError("");
    setMsg("");
    setBusy(true);
    try {
      // 行内已由用户显式选择导入方式（EFF / XXMI），选择即决定，不再二次弹窗
      const effItems = items.filter((it) => it.loader === "eff");
      const xxmiItems = items.filter((it) => (it.loader || "xxmi") !== "eff");
      const done: string[] = [];
      const errors: string[] = [];
      let effDone = 0;
      for (const it of effItems) {
        try {
          const res = await invoke<{ character: string; name: string }>("eff_import", {
            id: "endfield",
            path: it.path,
            character: it.character,
            name: it.name,
          });
          done.push(`${res.character}/${res.name}`);
          effDone++;
        } catch (e) {
          errors.push(`${it.name}: ${String(e)}`);
        }
      }
      if (xxmiItems.length > 0) {
        try {
          const names = await invoke<string[]>("batch_import", {
            items: xxmiItems.map((it) => ({ path: it.path, character: it.character, name: it.name })),
          });
          done.push(...names);
        } catch (e) {
          errors.push(String(e));
        }
      }
      await refresh();
      setImportCandidates(null);
      const xxmiDone = done.length - effDone;
      const summary = `已成功导入 ${done.length} 个 Mod（EFF ${effDone}/${effItems.length} · XXMI ${xxmiDone}/${xxmiItems.length}）`;
      if (errors.length > 0) {
        setError(`${summary}\n\n以下导入失败：\n${errors.join("\n")}`);
      } else {
        setMsg(summary);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  /** 整合包导入完成 */
  function handlePackDone(r: ModpackResult) {
    setPackOpen(false);
    const parts = [`整合包导入完成：${r.characters} 个角色 / ${r.mods} 个 Mod`];
    if (r.replaced) parts.push(`覆盖 ${r.replaced} 个同名`);
    if (r.skipped) parts.push(`跳过 ${r.skipped} 个同名`);
    if (r.failed.length) parts.push(`失败 ${r.failed.length} 个`);
    if (r.installed > 0) {
      setError("");
      setMsg(parts.join("，"));
    } else if (r.skipped > 0) {
      setError("");
      setMsg(`全部 ${r.skipped} 项同名已跳过（需要覆盖请勾选「覆盖同名」）`);
    } else {
      setMsg("");
      setError(
        r.failed.length
          ? `整合包导入失败：${r.failed[0].name}（${r.failed[0].error}）`
          : "整合包没有导入任何内容"
      );
    }
    refresh();
  }

  async function handleAddCharacter(name: string) {
    setError("");
    setMsg("");
    try {
      const created = await invoke<string>("add_character", { name });
      setMsg(`已创建角色「${created}」`);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleRenameCharacter(oldName: string, newName: string) {
    setError("");
    try {
      const applied = await invoke<string>("rename_character", {
        oldName,
        newName,
      });
      setMsg(`角色已重命名为「${applied}」`);
      if (selectedChar === oldName) setSelectedChar(applied);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  /** 退出弹窗「取消」：仅关闭弹窗，程序继续运行 */
  function handleExitCancel() {
    setConfirmExit(false);
  }

  /** 只有点「退出」才真正退出进程 */
  function handleExitConfirm() {
    invoke("exit_app").catch(() => {});
  }

  return (
    <div className="app">
      <header className="topbar">
        <div
          className="brand"
          role="link"
          tabIndex={0}
          title="跳转作者主页"
          onClick={() => openUrl("https://github.com/KobayashiWakaba1211").catch(() => {})}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              openUrl("https://github.com/KobayashiWakaba1211").catch(() => {});
            }
          }}
        >
          小林若葉Manager
        </div>
        <span className="current-game">
          {games.find((g) => g.id === activeGameId)?.name || "未选择游戏"}
        </span>
        <span
          className={`path-display ${(isPak ? !!pakActive && !!pakRepo && !pakPathError : !!modsPath) ? "" : "path-missing"}`}
          title={isPak
            ? (pakPathError || (!pakActive ? (isNeverness ? "点击设置游戏根目录" : "点击选择Mod 生效目录") : !pakRepo ? "点击设置Mod 仓库" : `生效目录：${pakActive}\nMod 仓库：${pakRepo}`))
            : (modsPath || "点击配置当前游戏的 Mods 目录")}
          onClick={() => {
            if (isPak ? (!pakActive || !pakRepo || !!pakPathError) : !modsPath) setNav("settings");
          }}
        >
          {isPak
            ? (pakPathError
              ? (isNeverness ? "游戏根目录无效（点击设置）" : !pakActive ? "未选择Mod 生效目录（点击设置）" : pakRepo ? "Mod 路径不可用（点击设置）" : "未配置Mod 仓库（点击设置）")
              : !pakActive
                ? (isNeverness ? "未配置游戏根目录（点击设置）" : "未选择Mod 生效目录（点击设置）")
                : !pakRepo ? "未配置Mod 仓库（点击设置）" : (isNeverness ? pakRepo : pakActive))
            : (modsPath || "未配置 Mods 目录（点击设置）")}
        </span>
        <button
          disabled={isPak}
          title={isPak ? `《${activeGame?.name || "该游戏"}》暂不支持悬浮窗` : "打开游戏内悬浮窗"}
          onClick={() => invoke("open_overlay").catch((e) => setError(String(e)))}
        >
          打开悬浮窗
        </button>
        {activeGameId === "endfield" && (
          <>
            <button
              className="eff-notes-btn"
              title="EFF 加载器的使用须知与注意事项（置顶悬浮窗）"
              onClick={() => invoke("eff_open_notes").catch((e) => setError(String(e)))}
            >
              📖 终末地 EFF 模组必看
            </button>
            <button
              className="eff-notes-btn eff-update-btn"
              disabled={effManualChecking}
              title="主动检测 EFF 加载器是否有新版本（GitHub：ssice-a/EFF），用于自动检测失败时兜底"
              onClick={() => void handleEffUpdateCheck()}
            >
              {effManualChecking ? "⏳ 检测中…" : "🔄 检测 EFF 更新"}
            </button>
          </>
        )}
      </header>

      {/* 底部居中浮层提示（自动关闭，悬停暂停） */}
      {(error || msg) && (
        <Toast
          key={`${error}|${msg}`}
          type={error ? "error" : "ok"}
          text={error || msg}
          onClose={() => {
            setError("");
            setMsg("");
          }}
        />
      )}

      <div className="layout">
        {/* 左侧导航 */}
        <nav className="sidebar">
          <ul className="nav-list">
            {NAV_ITEMS.map((item) => (
              <li
                key={item.key}
                className={nav === item.key ? "active" : ""}
                onClick={() => {
                  setNav(item.key);
                  // 切到「角色一览」时回到角色网格
                  if (item.key === "characters") setSelectedChar("");
                }}
              >
                <span className="nav-icon">{item.icon}</span>
                <span className="nav-label">{item.label}</span>
              </li>
            ))}
          </ul>

          {/* 启动面板（复刻 QAQM） */}
          {isNeverness ? <div className="launch-panel"><div className="launch-mode-label launch-mode-label-centered">启动异环MOD加载器</div><button className="launch-primary-btn" onClick={handleLaunch} disabled={launching}>{launching ? "启动中..." : "启动Aurora"}</button></div> : isPak ? <div className="launch-panel"><div className="launch-mode-label launch-mode-label-centered">{activeGame?.pak_launcher ? "Mod 启动器" : "启动程序（可选）"}</div>{activeGame?.pak_launcher ? <button className="launch-primary-btn" onClick={handleLaunch} disabled={launching}>{launching ? "启动中..." : `🚀 启动 ${activeGame?.name || "启动程序"}`}</button> : <button className="launch-primary-btn" onClick={() => void handleSelectPakLauncher()}>选择启动程序</button>}</div> : <div className="launch-panel">
            <div className="launch-mode-label">启动模式</div>
            <div className="launch-mode-buttons">
              {(launchConfig?.supported_modes ?? []).map((mode) => (
                <button
                  key={mode}
                  className={`launch-mode-btn ${launchMode === mode ? "active" : ""}`}
                  onClick={() => toggleLaunchMode(mode)}
                  title={
                    mode === "XXMI"
                      ? "带界面启动 XXMI Launcher"
                      : mode === "GIML"
                        ? "通过 GIML 加壳启动器启动（帧数解锁）"
                        : `通过 XXMI 注入 ${mode} 启动`
                  }
                >
                  {mode}
                </button>
              ))}
            </div>
            <button
              className="launch-primary-btn"
              onClick={handleLaunch}
              disabled={launching}
            >
              {launching ? (
                <><span className="launch-spinner" /> 启动中...</>
              ) : (
                <>{launchMode ? `🚀 启动 ${shortGameName(activeGameId)} (${launchMode})` : `🚀 原版启动 ${shortGameName(activeGameId)}`}</>
              )}
            </button>
          </div>}
        </nav>

        {/* 右侧内容 */}
        <main className="content">
          {games.length === 0 ? (
            <div className="empty">
              <div>
                <p>尚未添加任何游戏</p>
                <p className="hint">前往「切换游戏」页面，点击「＋ 添加其他游戏」，可选择添加 XXMI 模组游戏或 PAK 模组游戏</p>
                <button className="primary" onClick={() => setNav("games")}>＋ 前往添加游戏</button>
              </div>
            </div>
          ) : nav === "characters" ? (
            isPak ? (
              <NevernessCharactersView key={activeGameId} gameId={activeGameId} skinsCatalog={skinsCatalog} cardSize={cardSize} active={pakActive} disabled={pakRepo} pathError={pakPathError} onSettings={() => setNav("settings")} dropped={pakDropped} onDropHandled={() => setPakDropped([])} updateKeys={updateKeys} checkingUpdates={checkingUpdates} onCheckUpdates={checkModUpdates} />
            ) : !modsPath ? (
              <div className="empty">
                <div>
                  <p>尚未配置 Mods 目录</p>
                  <p className="hint">
                    当前游戏「{games.find((g) => g.id === activeGameId)?.name || "未选择"}」还没有设置 Mods
                    文件夹，请先选择它的 Mods 目录（例如 XXMI MODS\EndField Game\Mods）。
                  </p>
                  <button className="primary" onClick={() => setNav("settings")}>
                    ⚙️ 去系统设置配置
                  </button>
                </div>
              </div>
            ) : selectedChar && groups.some((g) => g.name === selectedChar) ? (
              <CharacterDetailView
                group={groups.find((g) => g.name === selectedChar)!}
                allCharacterNames={groups.map((g) => g.name)}
                gameId={activeGameId}
                skinsCatalog={skinsCatalog}
                modsPath={modsPath}
                onToggle={handleToggle}
                onExclusiveToggle={handleExclusiveToggle}
                singleMode={singleMode}
                onSingleModeChange={async (next) => {
                  if (singleModeSaving.current) return;
                  singleModeSaving.current = true;
                  refreshRevision.current++;
                  try {
                    await invoke("set_single_mode", { enabled: next });
                    refreshRevision.current++;
                    setSingleMode(next);
                    localStorage.setItem("qaqm.singleMode", next ? "1" : "0");
                    void invoke("notify_overlay_state_changed").catch((e) => console.warn("通知悬浮窗失败", e));
                  } catch (e) {
                    setError(String(e));
                  } finally {
                    singleModeSaving.current = false;
                  }
                }}
                onImport={handleImport}
                onBack={() => setSelectedChar("")}
                busy={busy}
                onRefresh={refresh}
                galleryCardSize={galleryCardSize}
                setMsg={setMsg}
                setError={setError}
                supportsEff={activeGameId === "endfield"}
                effConfigured={!!effState?.configured}
                onImportEffArchive={() => void handleEffImportPick("archive", selectedChar)}
                onImportEffFolder={() => void handleEffImportPick("folder", selectedChar)}
              />
            ) : (
              <CharactersView
                key={activeGameId}
                groups={groups}
                gameId={activeGameId}
                skinsCatalog={skinsCatalog}
                modsPath={modsPath}
                selectedChar={selectedChar}
                onSelect={setSelectedChar}
                onRename={handleRenameCharacter}
                onAddCharacter={handleAddCharacter}
                onPickArchives={handlePickArchives}
                onOpenPack={() => setPackOpen(true)}
                onRefreshAll={refresh}
                cardSize={cardSize}
                updateKeys={updateKeys}
                checkingUpdates={checkingUpdates}
                onCheckUpdates={checkModUpdates}
                supportsEff={activeGameId === "endfield"}
                effConfigured={!!effState?.configured}
                onImportEffArchive={() => void handleEffImportPick("archive", selectedChar)}
                onImportEffFolder={() => void handleEffImportPick("folder", selectedChar)}
              />
            )
          ) : nav === "market" ? (
            <MarketView
              key={activeGameId}
              gameId={activeGameId}
              isPak={isPak}
              groups={groups}
              modsPath={modsPath}
              pakActive={pakActive}
              pakDisabled={pakRepo}
              pakPathError={pakPathError}
              initialChar={selectedChar}
              heroScale={marketHeroScale}
              cardSize={marketCardSize}
              onInstalled={(installedGameId) => {
                if (activeGameRef.current === installedGameId) {
                  void refresh();
                }
              }}
              setMsg={setMsg}
              setError={setError}
              dlTasks={dlTasks}
              onTaskEnd={(id, status, note, targetPath) => {
                pendingTaskUrls.current.delete(id);
                setDlTasks((prev) =>
                  prev.map((t) => (t.id === id ? { ...t, status, note, targetPath } : t)),
                );
              }}
              onRegisterUrl={registerTaskUrl}
              onCancelTask={cancelDlTask}
            />
          ) : nav === "presets" && isPak ? (
            <PakPresetsView key={activeGameId} gameId={activeGameId} active={pakActive} disabled={pakRepo} pathError={pakPathError} onError={setError} />
          ) : nav === "presets" ? (
            <PresetsView
              presets={presets}
              presetName={presetName}
              setPresetName={setPresetName}
              onSave={handleSavePreset}
              onApply={handleApplyPreset}
              onDelete={handleDeletePreset}
            />
          ) : nav === "games" ? (
            <GamesView
              games={games}
              activeGameId={activeGameId}
              onSwitch={handleSwitchGame}
              onAddGame={handleAddGame}
              onPakGameAdded={handlePakGameAdded}
              onRemoveGame={handleRemoveGame}
              onRefreshGames={refreshGames}
            />
          ) : nav === "personal" ? (
            <PersonalizationView
              cardSize={cardSize}
              onCardSizeChange={handleCardSizeChange}
              galleryCardSize={galleryCardSize}
              onGalleryCardSizeChange={handleGalleryCardSizeChange}
              marketHeroScale={marketHeroScale}
              onMarketHeroScaleChange={handleMarketHeroScaleChange}
              marketCardSize={marketCardSize}
              onMarketCardSizeChange={handleMarketCardSizeChange}
            />
          ) : nav === "about" ? (
            <AboutView />
          ) : (
            <SettingsView
              downloadDir={downloadDir}
              onChangeDownloadDir={handleChangeDownloadDir}
              activeGameName={activeGame?.name || activeGameId}
              activeGameId={activeGameId}
              isPak={isPak}
              activeGame={activeGame}
              pakActive={pakActive}
              pakRoot={pakRoot}
              onPakRootChange={(path) => { localStorage.setItem("emm.pak.root", path); setNevernessPakRoot(path); }}
              pakDisabled={pakRepo}
              pakPathError={pakPathError}
              onPakDisabledChange={(path) => { localStorage.setItem("emm.pak.repository", path); setNevernessPakRepo(path); }}
              onChangePakRepo={() => void handleChangePakRepo()}
              onSelectPakActiveDir={() => void handleChangePakActiveDir()}
              onSelectPakLauncher={() => void handleSelectPakLauncher()}
              onClearPakLauncher={() => void handleClearPakLauncher()}
              activeModsPath={modsPath}
              onChangeModsPath={handleChangeModsPath}
              xxmiPath={xxmiPath}
              onChangeXxmiPath={handleChangeXxmiPath}
              launchConfig={launchConfig}
              onSaveLaunchConfig={handleSaveLaunchConfig}
              effState={activeGameId === "endfield" ? effState : null}
              effLatest={activeGameId === "endfield" ? effLatest : null}
              effUpdating={effUpdating}
              onEffApplyUpdate={() => void handleEffApplyUpdate()}
              onEffSetRepo={() => void handleEffChooseRepo(false)}
              effJunctionBusy={effJunctionBusy}
              onEffToggleJunctions={(enabled) => void handleEffToggleJunctions(enabled)}
              onEffMigrate={() => void handleEffMigrate(false)}
              onEffChooseActive={() => void handleEffChooseActive()}
            />
          )}
        </main>
      </div>

      {/* 全局下载中心（右下角） */}
      <DlCenter
        tasks={dlTasks}
        minimized={dlCenterMin}
        onToggle={() => setDlCenterMin(!dlCenterMin)}
        onCancel={cancelDlTask}
        onRemove={removeDlTask}
      />

      {showNevernessIntro && activeGameId === "neverness" && (
        <div className="modal-overlay neverness-intro-overlay">
          <div className="confirm-modal neverness-intro" role="dialog" aria-modal="true" aria-labelledby="neverness-intro-title">
            <h3 id="neverness-intro-title" className="confirm-title">异环 Mod 使用须知</h3>
            <p className="confirm-text"><strong>使用 Mod 可能违反游戏规则，存在游戏账号被处罚或封禁的风险。</strong>请自行了解相关规则并谨慎使用。</p>
            <p className="confirm-text">本应用仅负责管理 Mod 文件，不负责加载 Mod 或启动游戏。使用时需要单独下载并运行 Aurora Launcher，再由 Aurora 启动游戏。</p>
            <p className="confirm-text"><a className="aurora-download-link" href="https://gamebanana.com/tools/22803" onClick={(event) => { event.preventDefault(); void openUrl("https://gamebanana.com/tools/22803").catch((error) => setError(`打开下载页面失败：${String(error)}`)); }}>下载 Aurora Launcher</a></p>
            <p className="confirm-text">接下来请在系统设置中配置异环游戏根目录、Mod 仓库和 Aurora Launcher 程序路径。</p>
            <div className="confirm-actions"><button className="confirm-primary" onClick={() => {
              try { localStorage.setItem("emm.neverness.intro_acknowledged", "1"); }
              catch { setError("无法保存提示确认状态，下次进入时可能再次提示。"); }
              setShowNevernessIntro(false); setNav("settings");
            }}>我已了解，前往设置</button></div>
          </div>
        </div>
      )}

      {/* EFF 首次引导：设置 Mod 仓库（仅终末地；用户选择暂不设置后不再弹） */}
      {effSetupOpen && (
        <div className="modal-overlay" onClick={(e) => e.stopPropagation()}>
          <div className="confirm-modal eff-setup-modal" role="dialog" aria-modal="true" aria-labelledby="eff-setup-title">
            <h3 id="eff-setup-title" className="confirm-title">配置 EFF 模组仓库（明日方舟终末地）</h3>
            <p className="confirm-text">检测到终末地还支持 <strong>EFF</strong> 加载器的 Mod（存放于游戏目录 <code>plugin\mods</code>）。本管理器可以把 EFF Mod 与 XXMI Mod 纳入同一个角色管理。</p>
            <p className="confirm-text">管理方式与 PAK 游戏相同：<strong>Mod 实体存放在 EFF 仓库</strong>（按角色分文件夹），启用时在生效目录创建指向仓库的<strong>目录联接</strong>，停用时移除联接。</p>
            <p className="confirm-text">
              <strong>EFF 仓库路径要求：</strong>已存在的独立普通文件夹；不能与 EFF 生效目录（<code>plugin\mods</code>）相同或互相包含；<strong>不能放在游戏目录内</strong>。角色缩略图不会存进 EFF 仓库，直接复用 XXMI 同名角色的封面。
            </p>
            <div className="confirm-text eff-active-confirm">
              <div>
                <strong>请确认自动检测到的 EFF 生效目录</strong>
                {effState?.active && effState.active_auto ? "（自动推断，仅供核对）" : ""}
              </div>
              <div className="eff-active-confirm-row">
                <code className="download-dir-path" title={effState?.active || ""}>
                  {effState?.active || "未检测到（设置 EFF 仓库后仍可稍后再确认）"}
                </code>
                <button className="panel-btn" onClick={() => void handleEffChooseActive()}>
                  {effState?.active ? "📁 更改" : "📁 选择"}
                </button>
              </div>
              <div className="eff-active-confirm-hint">
                启用 EFF Mod 会在该目录创建指向仓库的目录联接。如果检测结果不对（例如游戏装在别的位置），请点击更改手动指定正确的 <code>plugin\mods</code> 文件夹；确认无误则直接进行下一步。
              </div>
            </div>
            <div className="confirm-actions">
              <button className="confirm-cancel" onClick={() => void handleEffIgnoreSetup()}>暂不设置</button>
              <button className="confirm-primary" onClick={() => void handleEffChooseRepo(true)}>选择 EFF 仓库文件夹</button>
            </div>
          </div>
        </div>
      )}

      {/* EFF 导入确认弹窗：角色确认 + 加载器错配提醒 */}
      {effImport && (
        <div className="modal-overlay" onClick={() => setEffImport(null)}>
          <div className="confirm-modal" role="dialog" aria-modal="true" onClick={(e) => e.stopPropagation()}>
            <div className="confirm-icon">EFF</div>
            <h3 className="confirm-title">导入 EFF Mod</h3>
            <p className="confirm-text">将把 <strong>{effImport.name}</strong> 复制到 EFF 仓库的对应角色目录，并在生效目录创建目录联接（自动启用）。不会修改来源文件，不覆盖仓库中的同名 Mod。</p>
            {effImport.looks_xxmi && (
              <p className="confirm-warn">⚠ 该文件夹的内容看起来是 XXMI 格式的 Mod（检测到 3DMigoto 特征）。作为 EFF Mod 导入可能无法被 EFF 加载；若同角色另启用了 XXMI 版本，同时生效可能崩溃。</p>
            )}
            {!effImport.looks_eff && !effImport.looks_xxmi && (
              <p className="confirm-warn">⚠ 未检测到 EFF 特征（mod.ini 中没有 source.path / [Mod] format）。请确认这是一个 EFF Mod。</p>
            )}
            <div className="eff-import-char-row">
              <span>所属角色：</span>
              <select
                className="panel-select"
                value={effImport.character}
                onChange={(e) => setEffImport({ ...effImport, character: e.target.value })}
              >
                {!groups.some((g) => g.name === effImport.character) && effImport.character && (
                  <option value={effImport.character}>{effImport.character}（自动识别）</option>
                )}
                {groups.map((g) => (
                  <option key={g.name} value={g.name}>{g.name}</option>
                ))}
              </select>
            </div>
            <p className="confirm-text">角色由 EFF Mod 内容（mod.ini 中的资源路径）自动识别；识别不到时可手动指定。</p>
            <div className="confirm-actions">
              <button className="confirm-cancel" onClick={() => setEffImport(null)}>取消</button>
              <button className="confirm-primary" disabled={busy || !effImport.character} onClick={() => void handleEffImportConfirm()}>
                {busy ? "导入中…" : "确认导入"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 退出确认（二级菜单） */}
      {confirmExit && (
        <div className="modal-overlay" onClick={() => setConfirmExit(false)}>
          <div className="modal exit-modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h3>退出程序</h3>
            </div>
            <div className="exit-body">
              <p>确定要退出「小林若葉Manager」吗？</p>
            </div>
            <div className="modal-foot exit-foot">
              <div className="modal-actions">
                <button onClick={handleExitCancel}>取消</button>
                <button className="primary" onClick={handleExitConfirm}>
                  退出
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 启动时发现新版本的弹窗 */}
      {startupUpdate && (
        <div className="modal-overlay" onClick={() => setStartupUpdate(null)}>
          <div className="modal update-modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h3>🚀 发现新版本 v{startupUpdate.latestVersion}</h3>
            </div>
            <div className="exit-body">
              <p>
                当前版本 v{startupUpdate.currentVersion}
                {startupUpdate.publishedAt && ` · 新版发布于 ${startupUpdate.publishedAt}`}
                ，建议更新以获得修复与新功能。
              </p>
              {startupUpdate.notes && (
                <pre className="update-modal-notes">{startupUpdate.notes}</pre>
              )}
            </div>
            <div className="modal-foot exit-foot">
              <div className="modal-actions">
                <button onClick={() => setStartupUpdate(null)}>稍后再说</button>
                <button
                  onClick={() => {
                    openUrl(startupUpdate.releaseUrl).catch(() => {});
                  }}
                >
                  打开发布页
                </button>
                <button
                  className="primary"
                  onClick={() => {
                    openUrl(startupUpdate.downloadUrl).catch(() => {});
                  }}
                  title={startupUpdate.downloadUrl}
                >
                  ⬇ 下载安装包
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 切到终末地时发现 EFF 加载器新版本 */}
      {effUpdate && (
        <div className="modal-overlay" onClick={dismissEffUpdate}>
          <div className="modal update-modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h3>🧩 发现新版 EFF v{effUpdate.latestVersion}</h3>
            </div>
            <div className="exit-body">
              <p>
                已安装 EFF v{effUpdate.installedVersion || "未知"}
                {effUpdate.publishedAt && ` · 新版发布于 ${effUpdate.publishedAt}`}
                。EFF 是终末地的 Mod 加载器，建议更新到最新版本以获得修复与兼容性改进。
              </p>
              <p>
                <strong>一键更新：</strong>由管理器下载官方 dll 包，校验版本后备份旧 <code>eff.dll</code> 并替换；
                <strong>保留现有 <code>plugin\eff.ini</code> 与 Mods</strong>（目录联接等配置不会被重置），更新完成后重启游戏生效。
                也可以点「打开发布页」手动下载安装。
              </p>
              {effUpdate.notes && (
                <pre className="update-modal-notes">{effUpdate.notes}</pre>
              )}
            </div>
            <div className="modal-foot exit-foot">
              <div className="modal-actions">
                <button onClick={dismissEffUpdate} disabled={effUpdating}>
                  稍后再说
                </button>
                <button
                  onClick={() => {
                    openUrl(effUpdate.releaseUrl).catch(() => {});
                  }}
                  disabled={effUpdating}
                >
                  打开发布页
                </button>
                <button
                  className="primary"
                  onClick={() => void handleEffApplyUpdate()}
                  disabled={effUpdating}
                  title="自动下载并替换 EFF 加载器组件（保留 eff.ini 与 Mods）"
                >
                  {effUpdating ? "⏳ 正在更新…" : "⬆ 一键更新 EFF"}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 拖拽遮罩 */}
      {dragActive && (
        <div className="drag-overlay">
          <div className="drag-overlay-inner">
            <div className="drag-icon">📥</div>
            <div className="drag-text">拖入压缩包 / Mod 文件夹 / 修复器</div>
            <div className="drag-sub">松开鼠标开始识别并导入</div>
          </div>
        </div>
      )}

      {/* 批量导入弹窗 */}
      {importCandidates && (
        <ImportDialog
          items={importCandidates}
          characters={groups.map((g) => g.name)}
          busy={busy}
          onCancel={() => setImportCandidates(null)}
          onConfirm={handleBatchImport}
          effEnabled={activeGameId === "endfield" && !!effState?.configured}
        />
      )}

      {/* 整合包导入弹窗 */}
      {packOpen && (
        <ModpackDialog onClose={() => setPackOpen(false)} onDone={handlePackDone} />
      )}
    </div>
  );
}

// ===== 底部浮层提示（Toast） =====
function Toast({
  type,
  text,
  onClose,
  duration = 5000,
}: {
  type: "error" | "ok";
  text: string;
  onClose: () => void;
  duration?: number;
}) {
  const [paused, setPaused] = useState(false);
  const [resumeKey, setResumeKey] = useState(0);
  // 用 ref 保存回调，避免父组件重渲染导致计时被重置
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    if (paused) return;
    const t = window.setTimeout(() => onCloseRef.current(), duration);
    return () => window.clearTimeout(t);
  }, [paused, duration, resumeKey]);

  return (
    <div
      className={`toast ${type}`}
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => {
        setPaused(false);
        setResumeKey((k) => k + 1);
      }}
    >
      <span className="toast-icon">{type === "error" ? "⚠️" : "✓"}</span>
      <span className="toast-text">{text}</span>
      <button className="toast-close" title="关闭" onClick={onClose}>
        ✕
      </button>
      <span
        key={resumeKey}
        className={`toast-progress ${paused ? "paused" : ""}`}
        style={{ animationDuration: `${duration}ms` }}
      />
    </div>
  );
}

// ===== 角色选择器（单击展开 + 搜索 + 可新建） =====
function CharacterPicker({
  value,
  characters,
  onChange,
}: {
  value: string;
  characters: string[];
  onChange: (name: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [popStyle, setPopStyle] = useState<React.CSSProperties>({});
  const btnRef = useRef<HTMLButtonElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  // 展开后把内联搜索框聚焦（此时它已替换按钮，处于正常文档流）
  useEffect(() => {
    if (!open) return;
    const t = window.setTimeout(() => inputRef.current?.focus(), 0);
    return () => window.clearTimeout(t);
  }, [open]);

  // 弹层用 fixed + 计算坐标：避免被 .import-list / .modal 的 overflow 裁掉
  function openMenu() {
    const el = btnRef.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const width = Math.max(r.width, 220);
    const left = Math.max(8, Math.min(r.left, window.innerWidth - width - 8));
    const spaceBelow = window.innerHeight - r.bottom - 12;
    const openUp = spaceBelow < 200 && r.top > spaceBelow;
    setPopStyle(
      openUp
        ? { left, bottom: window.innerHeight - r.top + 4, width }
        : { left, top: r.bottom + 4, width },
    );
    setQuery("");
    setOpen(true);
  }

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (
        popRef.current?.contains(t) ||
        btnRef.current?.contains(t) ||
        inputRef.current?.contains(t)
      ) {
        return;
      }
      setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    // 只在外层滚动时关闭；列表自身滚动 / 输入时内容收缩引起的滚动不能关
    const onScroll = (e: Event) => {
      const t = e.target;
      if (t instanceof Node && popRef.current?.contains(t)) return;
      setOpen(false);
    };
    const onResize = () => setOpen(false);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResize);
    };
  }, [open]);

  const q = query.trim();
  const lower = q.toLowerCase();
  const filtered = q ? characters.filter((c) => c.toLowerCase().includes(lower)) : characters;
  const exact = characters.some((c) => c === q);
  const invalid = /[\\/:*?"<>|]/.test(q);
  const canCreate = q.length > 0 && !exact && !invalid;

  function pick(name: string) {
    onChange(name);
    setOpen(false);
  }

  function onSearchKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.key !== "Enter") return;
    e.preventDefault();
    if (canCreate) pick(q);
    else if (filtered.length > 0) pick(filtered[0]);
  }

  return (
    <>
      {open ? (
        <input
          ref={inputRef}
          className="char-picker-input"
          value={query}
          placeholder="搜索或输入新角色名…"
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={onSearchKeyDown}
          autoComplete="off"
          spellCheck={false}
        />
      ) : (
        <button
          ref={btnRef}
          type="button"
          className={`char-picker-btn ${value ? "matched" : "unmatched"}`}
          title={value || "点击选择，或输入新角色名"}
          onClick={openMenu}
        >
          <span className="char-picker-text">{value || "选择角色…"}</span>
          <span className="char-picker-caret">▾</span>
        </button>
      )}

      {open &&
        createPortal(
          <div
            ref={popRef}
            className="char-picker-pop"
            style={popStyle}
            onMouseDown={(e) => e.stopPropagation()}
          >
            <div className="char-picker-list">
              {filtered.map((c) => (
                <button
                  key={c}
                  type="button"
                  className={`char-picker-item ${c === value ? "active" : ""}`}
                  onClick={() => pick(c)}
                >
                  {c}
                </button>
              ))}
              {canCreate && (
                <button
                  type="button"
                  className="char-picker-item create"
                  onClick={() => pick(q)}
                  title="安装时会自动创建该角色文件夹"
                >
                  ＋ 新建角色「{q}」
                </button>
              )}
              {filtered.length === 0 && !canCreate && (
                <div className="char-picker-empty">
                  {invalid ? '角色名不能包含 \\ / : * ? " < > |' : "没有匹配的角色"}
                </div>
              )}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}

// ===== 批量导入弹窗 =====
function ImportDialog({
  items,
  characters,
  busy,
  onCancel,
  onConfirm,
  pakMode = false,
  error = "",
  effEnabled = false,
}: {
  items: ImportCandidate[];
  characters: string[];
  busy: boolean;
  onCancel: () => void;
  onConfirm: (list: { path: string; character: string; name: string; loader?: string }[]) => void;
  pakMode?: boolean;
  error?: string;
  /** 终末地且已配置 EFF 仓库时，允许在行内切换 XXMI / EFF 导入方式 */
  effEnabled?: boolean;
}) {
  const [rows, setRows] = useState(
    items.map((it) => {
      const useEff = effEnabled && !!it.looks_eff;
      return {
        ...it,
        selected: true,
        character: useEff ? (it.eff_character || it.character || "") : (it.character || ""),
        name: it.name,
        /** 每行导入方式：EFF 检测项默认 EFF，其余 XXMI */
        loader: (useEff ? "eff" : "xxmi") as "xxmi" | "eff",
        xxmiCharacter: it.character || "",
        effCharacter: it.eff_character || it.character || "",
      };
    })
  );

  // 切换某行的导入方式：角色安装位置随之切换到对应侧的候选
  function switchLoader(index: number, loader: "xxmi" | "eff") {
    setRows((prev) =>
      prev.map((r, i) => {
        if (i !== index || r.loader === loader) return r;
        const character = loader === "eff" ? (r.effCharacter || r.character) : (r.xxmiCharacter || r.character);
        return { ...r, loader, character };
      }),
    );
  }

  // 本次弹窗内可选的角色列表：包含已有角色 + 本轮新建的（新建后其他行也能直接选）
  const [chars, setChars] = useState<string[]>(characters);

  function pickCharacter(index: number, name: string) {
    setRows((prev) => {
      const next = [...prev];
      next[index] = { ...next[index], character: name };
      return next;
    });
    setChars((prev) => (prev.includes(name) ? prev : [...prev, name]));
  }

  const selectedCount = rows.filter((r) => r.selected && r.character).length;
  const matchedCount = rows.filter((r) => r.character).length;
  const effCount = rows.filter((r) => r.selected && r.loader === "eff").length;

  return (
    <div className="modal-overlay" onClick={onCancel}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h3>📦 批量导入 Mod</h3>
          <button className="modal-close" onClick={onCancel}>
            ✕
          </button>
        </div>

        <div className="modal-tip">
          {pakMode ? <>请选择安装位置。支持 ZIP、7z、RAR 压缩包、已解压的 Mod 文件夹与 .pak 文件（同名 .ucas / .utoc 会自动一并导入）；将复制到 Mod 仓库并建立启用联接，不修改来源、不覆盖同名 Mod。</> : <>已识别 <strong>{rows.length}</strong> 项，<span className="ok-text">{matchedCount} 项自动匹配角色</span>。绿色为已匹配，橙色为未匹配，请确认后安装。{effCount > 0 && <>检测到 <strong>{effCount}</strong> 项疑似 EFF Mod，已默认按 <strong>EFF</strong> 导入，可在行内切换为 XXMI。</>}</>}
          {error && <p role="alert">{error}</p>}
        </div>

        <div className="import-head">
          <span className="col-check" />
          <span className="col-name">MOD 名称</span>
          <span className="col-char">安装位置</span>
        </div>

        <div className="import-list">
          {rows.map((r, i) => (
            <div className="import-row" key={`${r.path}-${i}`}>
              <input
                type="checkbox"
                className="col-check"
                checked={r.selected}
                onChange={(e) => {
                  const next = [...rows];
                  next[i] = { ...r, selected: e.target.checked };
                  setRows(next);
                }}
              />
              <div className="col-name">
                <input
                  className="import-name-input"
                  value={r.name}
                  onChange={(e) => {
                    const next = [...rows];
                    next[i] = { ...r, name: e.target.value };
                    setRows(next);
                  }}
                />
                <div className="import-file" title={r.path}>
                  {/\.(zip|rar|7z)$/i.test(r.path) ? "" : "📁 "}
                  {r.path.split(/[\\/]/).pop()}
                </div>
                {r.looks_eff && effEnabled && (
                  <div
                    className={`import-loader-choice ${r.loader === "eff" ? "is-eff" : "is-xxmi"}`}
                    title="检测到 EFF 的 mod.ini 特征（source.path / [Mod] format）。选择导入方式：EFF 走 EFF 仓库 + 目录联接；XXMI 走 Mods 目录 + DISABLED_ 前缀。同角色同时启用两种加载器的 Mod 可能导致游戏崩溃"
                  >
                    <span className="import-loader-badge">⚡ 检测为 EFF Mod</span>
                    <span className="import-loader-label">导入方式</span>
                    <div className="import-loader-seg">
                      <button
                        type="button"
                        className={`loader-chip ${r.loader === "eff" ? "active eff" : ""}`}
                        onClick={() => switchLoader(i, "eff")}
                      >
                        EFF
                      </button>
                      <button
                        type="button"
                        className={`loader-chip ${r.loader !== "eff" ? "active xxmi" : ""}`}
                        onClick={() => switchLoader(i, "xxmi")}
                      >
                        XXMI
                      </button>
                    </div>
                    {r.loader === "eff" && <span className="import-loader-hint">导入 EFF 仓库并自动启用（目录联接）</span>}
                    {r.loader !== "eff" && <span className="import-loader-hint warn">⚠ 与检测结果不一致，可能无法被 XXMI 加载</span>}
                  </div>
                )}
                {r.looks_eff && !effEnabled && (
                  <div className="import-loader-warn" title="检测到 EFF 的 mod.ini 特征（source.path / [Mod] format）；作为 XXMI Mod 导入可能无效，若同角色另有 EFF Mod 同时生效可能崩溃">
                    ⚠ 疑似 EFF Mod，请先在系统设置配置 EFF 仓库后再选择按 EFF 导入（仅终末地支持）
                  </div>
                )}
              </div>
              <div className="col-char">
                <CharacterPicker
                  value={r.character}
                  characters={chars}
                  onChange={(name) => pickCharacter(i, name)}
                />
              </div>
            </div>
          ))}
        </div>

        <div className="modal-foot">
          <span className="modal-stat">
            共 {rows.length} 项 · 已选 {selectedCount} 项可安装
          </span>
          <div className="modal-actions">
            <button onClick={onCancel}>取消</button>
            <button
              className="primary"
              disabled={busy || selectedCount === 0}
              onClick={() =>
                onConfirm(
                  rows
                    .filter((r) => r.selected && r.character)
                    .map((r) => ({
                      path: r.path,
                      character: r.character,
                      name: r.name,
                      loader: r.loader,
                    }))
                )
              }
            >
              {busy ? "安装中…" : `开始安装 (${selectedCount})`}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

// ===== 整合包导入弹窗 =====
function ModpackDialog({
  onClose,
  onDone,
}: {
  onClose: () => void;
  onDone: (r: ModpackResult) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [info, setInfo] = useState<ModpackInfo | null>(null);
  const [err, setErr] = useState("");
  const [overwrite, setOverwrite] = useState(false);
  const [progress, setProgress] = useState<{ current: number; total: number; name: string } | null>(
    null
  );

  // 导入进度（后端逐项 emit）
  useEffect(() => {
    let alive = true;
    let un: (() => void) | undefined;
    listen<{ current: number; total: number; name: string }>("modpack-progress", (e) => {
      if (alive) setProgress(e.payload);
    }).then((u) => {
      un = u;
    });
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  async function analyze(source: string) {
    setErr("");
    setBusy(true);
    setProgress(null);
    try {
      const res = await invoke<ModpackInfo>("modpack_analyze", { source });
      setInfo(res);
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
      setPicking(false);
    }
  }

  async function pickFolder() {
    setPicking(true);
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "选择整合包文件夹（含 Mods\\角色\\具体Mod）",
      });
      if (typeof picked === "string") await analyze(picked);
      else setPicking(false);
    } catch (e) {
      setErr(String(e));
      setPicking(false);
    }
  }

  async function pickArchive() {
    setPicking(true);
    try {
      const picked = await open({
        multiple: false,
        title: "选择整合包压缩包",
        filters: [{ name: "整合包", extensions: ["zip", "7z", "rar"] }],
      });
      if (typeof picked === "string") await analyze(picked);
      else setPicking(false);
    } catch (e) {
      setErr(String(e));
      setPicking(false);
    }
  }

  /** 切换识别层级 */
  async function switchLevel(path: string) {
    if (!info || path === info.mods_root) return;
    setErr("");
    setSwitching(true);
    try {
      const res = await invoke<ModpackInfo>("modpack_inspect", {
        modsRoot: path,
        tempDir: info.temp_dir,
        source: info.source,
      });
      setInfo(res);
    } catch (e) {
      setErr(String(e));
    } finally {
      setSwitching(false);
    }
  }

  async function startImport() {
    if (!info) return;
    setErr("");
    setBusy(true);
    try {
      const r = await invoke<ModpackResult>("modpack_import", {
        modsRoot: info.mods_root,
        tempDir: info.temp_dir,
        overwrite,
      });
      onDone(r);
    } catch (e) {
      setErr(String(e));
      setProgress(null);
    } finally {
      setBusy(false);
    }
  }

  function cancel() {
    if (busy) return;
    // 压缩包解压出的临时目录要清掉
    if (info?.temp_dir) {
      invoke("modpack_cleanup", { path: info.temp_dir }).catch(() => {});
    }
    onClose();
  }

  const totalItems = info ? info.mod_count + info.loose_file_count : 0;
  const pct =
    progress && progress.total > 0
      ? Math.min(100, Math.round((progress.current / progress.total) * 100))
      : 0;

  return (
    <div className="modal-overlay" onClick={cancel}>
      <div className="modal pack-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <h3>🧩 整合包导入</h3>
          <button className="modal-close" onClick={cancel} disabled={busy}>
            ✕
          </button>
        </div>

        {!info ? (
          <>
            <div className="modal-tip">
              按「<strong>Mods\角色\具体Mod</strong>」三层结构识别，整包覆盖到当前 Mods 目录。
              支持选择解压后的文件夹，也可以直接选 zip / 7z / rar（会自动解压）。
            </div>
            <div className="pack-choose">
              <button className="pack-choice" onClick={pickFolder} disabled={picking || busy}>
                <span className="pack-choice-icon">📁</span>
                <span className="pack-choice-title">选择文件夹</span>
                <span className="pack-choice-desc">含 Mods 文件夹，或直接是角色层目录</span>
              </button>
              <button className="pack-choice" onClick={pickArchive} disabled={picking || busy}>
                <span className="pack-choice-icon">🗜️</span>
                <span className="pack-choice-title">选择压缩包</span>
                <span className="pack-choice-desc">zip / 7z / rar，自动解压后识别</span>
              </button>
            </div>
            {picking && !busy && (
              <div className="pack-hint">正在等待选择文件…</div>
            )}
            {busy && <div className="pack-hint">正在识别整合包（压缩包会先解压，请稍候）…</div>}
            {err && <div className="pack-error">{err}</div>}
          </>
        ) : (
          <>
            <div className="modal-tip">
              来源：<span className="pack-path" title={info.source}>{info.source}</span>
            </div>

            <div className="pack-body">
              <div className="pack-stats">
                <div className="pack-stat">
                  <b>{info.character_count}</b>
                  <span>角色</span>
                </div>
                <div className="pack-stat">
                  <b>{info.mod_count}</b>
                  <span>Mod</span>
                </div>
                <div className={`pack-stat ${info.conflict_count ? "warn" : ""}`}>
                  <b>{info.conflict_count}</b>
                  <span>同名冲突</span>
                </div>
                <div className="pack-stat">
                  <b>{info.loose_file_count}</b>
                  <span>散文件</span>
                </div>
              </div>

              {info.candidates.length > 1 && (
                <label className="pack-level">
                  <span>识别层级</span>
                  <select
                    value={info.mods_root}
                    disabled={switching || busy}
                    onChange={(e) => switchLevel(e.target.value)}
                  >
                    {info.candidates.map((c) => (
                      <option key={c.path} value={c.path}>
                        {c.label}（{c.character_count} 角色 / {c.mod_count} Mod）
                      </option>
                    ))}
                  </select>
                </label>
              )}

              <div className="pack-chars">
                {info.characters.map((c) => (
                  <div className="pack-char" key={c.name}>
                    <div className="pack-char-head">
                      <span className="pack-char-name">{c.name}</span>
                      {c.exists && <span className="pack-badge exists">已存在</span>}
                      <span className="pack-char-count">{c.mod_count} Mod</span>
                    </div>
                    <div className="pack-entries">
                      {c.entries.map((e) => (
                        <span
                          key={`${c.name}-${e.name}`}
                          className={`pack-entry ${e.kind === "file" ? "file" : ""} ${
                            e.conflict ? "conflict" : ""
                          } ${e.disabled ? "disabled" : ""}`}
                          title={
                            e.kind === "file"
                              ? "角色目录下的文件"
                              : e.disabled
                              ? "包内为停用状态（保留 DISABLED_ 前缀）"
                              : "Mod 目录"
                          }
                        >
                          {e.name}
                          {e.conflict && <em>同名</em>}
                        </span>
                      ))}
                    </div>
                  </div>
                ))}
              </div>

              {info.conflict_count > 0 && (
                <label className="pack-overwrite">
                  <input
                    type="checkbox"
                    checked={overwrite}
                    disabled={busy}
                    onChange={(e) => setOverwrite(e.target.checked)}
                  />
                  <span>
                    覆盖同名的 <b>{info.conflict_count}</b> 项（旧目录移到回收站，可还原）；
                    不勾选则跳过这些同名 Mod
                  </span>
                </label>
              )}

              {busy && (
                <div className="pack-progress">
                  <div className="pack-progress-bar">
                    <div className="pack-progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                  <div className="pack-progress-text">
                    <span>
                      {progress?.current ?? 0} / {progress?.total ?? totalItems}
                    </span>
                    <span className="pack-progress-name">{progress?.name || "准备中…"}</span>
                  </div>
                </div>
              )}

              {err && <div className="pack-error">{err}</div>}
            </div>

            <div className="modal-foot">
              <span className="modal-stat">
                将导入 {info.character_count} 个角色 · {totalItems} 项内容
              </span>
              <div className="modal-actions">
                <button onClick={cancel} disabled={busy}>
                  取消
                </button>
                <button className="primary" disabled={busy || totalItems === 0} onClick={startImport}>
                  {busy ? "导入中…" : `开始导入`}
                </button>
              </div>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

// ===== 角色一览视图 =====
/** 文档坐标矩形（相对页面，不受容器滚动影响） */
type DocRect = {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
};

function CharactersView({
  groups,
  gameId,
  skinsCatalog,
  modsPath,
  selectedChar,
  onSelect,
  onRename,
  onAddCharacter,
  onPickArchives,
  onOpenPack,
  onRefreshAll,
  cardSize,
  updateKeys,
  checkingUpdates,
  onCheckUpdates,
  pakMode = false,
  onPickFolder,
  supportsEff = false,
  effConfigured = false,
  onImportEffArchive,
  onImportEffFolder,
}: {
  groups: CharacterGroup[];
  gameId: string;
  skinsCatalog: Record<string, { characters: any[] }>;
  modsPath: string;
  selectedChar: string;
  onSelect: (c: string) => void;
  onRename: (oldName: string, newName: string) => void;
  onAddCharacter: (name: string) => void;
  onPickArchives: () => void;
  /** PAK 模式：选择已解压的 Mod 文件夹导入 */
  onPickFolder?: () => void;
  onOpenPack: () => void;
  onRefreshAll: () => void;
  cardSize: number;
  /** 有新版本的市场安装 Mod（rel_path 集合） */
  updateKeys: string[];
  /** 更新检测进行中 */
  checkingUpdates: boolean;
  /** 触发更新检测 */
  onCheckUpdates: (force?: boolean) => void;
  pakMode?: boolean;
  /** 终末地：是否支持 EFF 加载器 */
  supportsEff?: boolean;
  /** 终末地：是否已配置 EFF 仓库 */
  effConfigured?: boolean;
  /** 终末地：导入 EFF 压缩包 */
  onImportEffArchive?: () => void;
  /** 终末地：导入 EFF 文件夹 */
  onImportEffFolder?: () => void;
}) {
  const [editing, setEditing] = useState<string>("");
  const [editValue, setEditValue] = useState("");
  const [addingChar, setAddingChar] = useState(false);
  const [newCharName, setNewCharName] = useState("");
  const [search, setSearch] = useState("");
  const [coverBust, setCoverBust] = useState<Record<string, number>>({});
  const [coverBusy, setCoverBusy] = useState<string>("");

  /** 更换角色封面：选择图片 → 复制为 _cover.png */
  async function handlePickCover(charName: string) {
    if (coverBusy) return;
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp", "bmp"] }],
      });
      if (typeof picked !== "string") return;
      setCoverBusy(charName);
      if (pakMode) {
        await invoke("pak_set_character_cover", { repo: modsPath, character: charName, imagePath: picked });
      } else {
        await invoke("set_character_cover", { character: charName, imagePath: picked });
      }
      setCoverBust((prev) => ({ ...prev, [charName]: Date.now() }));
      onRefreshAll();
    } catch (e) {
      alert(`更换封面失败：${String(e)}`);
    } finally {
      setCoverBusy("");
    }
  }
  const [filter, setFilter] = useState<"all" | "hasMods" | "hasEnabled" | "hasUpdates" | "dual">(() => {
    const saved = localStorage.getItem("qaqm.characterFilter");
    const valid = saved === "hasMods" || saved === "hasEnabled" || saved === "dual"
      || (!pakMode && saved === "hasUpdates");
    return valid ? saved as "hasMods" | "hasEnabled" | "hasUpdates" | "dual" : "all";
  });
  const [sortBy, setSortBy] = useState<"recent" | "mods" | "name" | "custom">(() => {
    const saved = localStorage.getItem("qaqm.characterSort");
    return saved === "mods" || saved === "name" || saved === "custom" ? saved : "recent";
  });
  // 恢复「有更新」筛选时重新获取本次会话的更新结果。
  useEffect(() => {
    if (filter === "hasUpdates") onCheckUpdates();
  }, []);
  // 角色自定义顺序（拖拽排序后保存到 config.json）
  const [charOrder, setCharOrder] = useState<string[]>([]);
  // 拖拽排序进行中：源卡片名 / 插入目标（卡片名 + 方向）
  const [dragName, setDragName] = useState<string | null>(null);
  // side='left'：源插到该卡前面（该卡往右挤）；side='right'：源插到该卡后面（该卡往左挤）
  const [dragTarget, setDragTarget] = useState<{ name: string; side: "left" | "right" } | null>(null);
  // 拖拽结束后短暂屏蔽 click（避免拖拽误触发进入详情页）
  const [justDragged, setJustDragged] = useState(false);
  // 鼠标拖拽排序：mousedown 起点（超过移动阈值才视为拖拽，否则是普通点击）
  const dragStartRef = useRef<{ name: string; x: number; y: number } | null>(null);

  // 加载角色自定义顺序
  useEffect(() => {
    invoke<string[]>("get_character_order")
      .then((order) => setCharOrder(order || []))
      .catch(() => {});
  }, []);

  const query = search.trim().toLowerCase();
  let visibleGroups = groups.filter((g) => {
    if (query) {
      const hitName = g.name.toLowerCase().includes(query);
      const hitPy =
        (g.pinyin || "").includes(query) ||
        (g.pinyin_initials || "").includes(query);
      if (!hitName && !hitPy) return false;
    }
    if (filter === "hasMods") return g.total_count > 0;
    if (filter === "hasEnabled") return g.enabled_count > 0;
    if (filter === "hasUpdates") {
      // 角色（或其分区）下存在有新版本的市场安装 Mod
      return g.mods.some((m) => updateKeys.includes(m.rel_path)) ||
        g.mods.some((m) => updateKeys.includes(`${g.name}/${m.folder_name}`));
    }
    if (filter === "dual") {
      // 双加载器：同一角色同时启用了 XXMI 与 EFF 的 Mod（可能崩溃的危险组合）
      return g.mods.some((m) => m.loader === "eff" && m.enabled) &&
        g.mods.some((m) => (m.loader || "xxmi") !== "eff" && m.enabled);
    }
    return true;
  });

  // 拖拽中的实时预览顺序：把源插入到目标位置（side 决定该卡被往左还是往右挤）
  const previewOrder = (() => {
    if (!dragName) return null;
    const base = getBaseOrder();
    const fromIdx = base.indexOf(dragName);
    if (fromIdx === -1) return null;
    const next = [...base];
    next.splice(fromIdx, 1);
    if (dragTarget) {
      const toIdx = next.indexOf(dragTarget.name);
      if (toIdx !== -1) {
        // left = 插到该卡前（该卡往右挤）；right = 插到该卡后（该卡往左挤）
        next.splice(dragTarget.side === "right" ? toIdx + 1 : toIdx, 0, dragName);
      } else {
        next.splice(fromIdx, 0, dragName);
      }
    } else {
      next.splice(fromIdx, 0, dragName); // 死区/空白：源回原位
    }
    return next;
  })();

  // 排序
  visibleGroups = [...visibleGroups].sort((a, b) => {
    if (previewOrder) {
      // 拖拽中：按预览顺序排（覆盖其它排序方式，实时让位）
      return previewOrder.indexOf(a.name) - previewOrder.indexOf(b.name);
    }
    if (sortBy === "recent")
      return (
        b.enabled_count - a.enabled_count ||
        b.total_count - a.total_count ||
        a.name.localeCompare(b.name, "zh")
      );
    if (sortBy === "mods") return b.total_count - a.total_count || a.name.localeCompare(b.name, "zh");
    if (sortBy === "custom") {
      // 自定义顺序：按 charOrder 里的位置排，未列出的角色按名称排后面
      const idx = (n: string) => {
        const i = charOrder.indexOf(n);
        return i === -1 ? charOrder.length : i;
      };
      return (
        idx(a.name) - idx(b.name) ||
        a.name.localeCompare(b.name, "zh")
      );
    }
    return a.name.localeCompare(b.name, "zh");
  });

  const totalMods = groups.reduce((s, g) => s + g.total_count, 0);
  const totalSkins = groups.reduce(
    (s, g) => s + findCharacterSkins(skinsCatalog, gameId, g.name).length,
    0
  );

  function startEdit(name: string) {
    setEditing(name);
    setEditValue(name);
  }

  function commitEdit() {
    const target = editing;
    const next = editValue.trim();
    setEditing("");
    if (target && next && next !== target) {
      onRename(target, next);
    }
  }

  function commitAdd() {
    const name = newCharName.trim();
    setAddingChar(false);
    setNewCharName("");
    if (name) onAddCharacter(name);
  }

  // ===== 角色卡片拖拽排序（鼠标事件自绘，不用 HTML5 DnD） =====
  // 背景：Tauri 的 dragDropEnabled(默认 true) 会拦截 WebView2 原生拖放路径，
  // 导致 HTML5 dragstart/dragover/drop 在真实鼠标操作下不触发（显示禁止光标）。
  // 拖入 zip 导入又依赖 Tauri 原生拖放，因此卡片排序改用 mousedown/mousemove/mouseup 实现。
  // 动效：幽灵卡片跟手（DOM 直操） + 实时预览顺序 + FLIP 让位动画。

  // 幽灵卡片（克隆源卡片，fixed 定位跟手；不进 React 状态保证流畅）
  const ghostRef = useRef<{
    el: HTMLElement;
    baseX: number;
    baseY: number;
    offX: number;
    offY: number;
    /** 幽灵卡片尺寸（= 源卡片大小，让位判定范围） */
    w: number;
    h: number;
    /** 当前光标位置（推算幽灵矩形用） */
    curX: number;
    curY: number;
  } | null>(null);
  // 每张卡片的 DOM 引用（FLIP 动画测位置用）
  const cardRefs = useRef(new Map<string, HTMLElement>());
  // 滚动容器（.view）引用：槽位用文档坐标，滚动偏移从这里取
  const viewRef = useRef<HTMLDivElement | null>(null);
  // 上一次渲染的卡片位置快照（FLIP 旧位置，文档坐标）
  const prevRects = useRef(new Map<string, DocRect>());
  // 本轮槽位矩形快照（纯布局位置的文档坐标，让位判定用——与动画解耦防震荡、滚动不影响）
  const slotRectsRef = useRef(new Map<string, DocRect>());
  // FLIP 统一清理 timer（新一轮作废旧轮，防竞态残留）
  const flipTimerRef = useRef<number | undefined>(undefined);
  // dragTarget 的 ref 镜像（onUp 读取用：effect 依赖不含 dragTarget，
  // 闭包里的 state 是拖拽开始时的旧值，必须走 ref 才能拿到最新判定）
  const dragTargetRef = useRef<{ name: string; side: "left" | "right" } | null>(null);

  /** 按下卡片：记录起点（左键、且不在按钮/输入框上）。
   *  拖拽排序仅在「自定义」排序下可用，其它排序按下视为普通点击。 */
  function handleCardMouseDown(e: React.MouseEvent, name: string) {
    if (e.button !== 0) return;
    if (sortBy !== "custom") return; // 仅自定义排序可拖拽
    const t = e.target as HTMLElement;
    if (t.closest("button, input, textarea, .cover-edit-btn")) return;
    if (editing === name) return;
    dragStartRef.current = { name, x: e.clientX, y: e.clientY };
  }

  /** 基础顺序：优先用已有 charOrder，未列出的补后面（按名称），剔除失效名 */
  function getBaseOrder(): string[] {
    const allNames = groups.map((g) => g.name);
    const base =
      charOrder.length > 0 ? [...charOrder] : [...allNames].sort((a, b) => a.localeCompare(b, "zh"));
    for (const n of allNames) {
      if (!base.includes(n)) base.push(n);
    }
    return base.filter((n) => allNames.includes(n));
  }

  /** 拖拽重排核心：把 source 插到 target 的 side 侧并持久化。
   *  left = 该卡往右挤（源在其前）；right = 该卡往左挤（源在其后）。
   *  注意：不自动切换排序方式——「自定义」必须手动选择（仅自定义下可拖拽）。 */
  function commitDragOrder(
    source: string,
    target: { name: string; side: "left" | "right" }
  ) {
    const validBase = getBaseOrder();
    const fromIdx = validBase.indexOf(source);
    if (fromIdx === -1 || validBase.indexOf(target.name) === -1) return;

    const next = [...validBase];
    next.splice(fromIdx, 1);
    // 移除源后重新定位目标卡，按 side 决定插到其前/后
    const reIdx = next.indexOf(target.name);
    const toIdx = reIdx === -1 ? next.length : reIdx + (target.side === "right" ? 1 : 0);
    next.splice(toIdx, 0, source);

    setCharOrder(next);
    invoke("set_character_order", { order: next }).catch(() => {});
  }

  /** 创建幽灵卡片（克隆源卡片 DOM，fixed 定位跟手）。兜底：先清掉任何残留 ghost，保证单例 */
  function createGhost(source: string, x: number, y: number) {
    document.querySelectorAll(".char-ghost").forEach((el) => el.remove());
    const srcEl = cardRefs.current.get(source);
    if (!srcEl) return;
    const rect = srcEl.getBoundingClientRect();
    const ghost = srcEl.cloneNode(true) as HTMLElement;
    ghost.className = "char-card char-ghost";
    ghost.style.width = `${rect.width}px`;
    ghost.style.height = `${rect.height}px`;
    ghost.style.left = `${rect.left}px`;
    ghost.style.top = `${rect.top}px`;
    document.body.appendChild(ghost);
    // 下一帧加浮起状态（scale + 阴影，走 CSS 过渡）
    requestAnimationFrame(() => ghost.classList.add("char-ghost-active"));
    ghostRef.current = {
      el: ghost,
      baseX: rect.left,
      baseY: rect.top,
      // offX/offY 基于按下点（st.x/st.y），不是触发拖拽的 mousemove 位置——
      // 否则抓取点会漂移（阈值 6px 的两倍），ghost 视觉中心与判定中心都对不准
      offX: x - rect.left,
      offY: y - rect.top,
      w: rect.width,
      h: rect.height,
      curX: x,
      curY: y,
    };
  }

  /** 移动幽灵卡片到光标处（保持抓取点偏移） */
  function moveGhost(x: number, y: number) {
    const g = ghostRef.current;
    if (!g) return;
    g.curX = x;
    g.curY = y;
    const dx = x - g.offX - g.baseX;
    const dy = y - g.offY - g.baseY;
    g.el.style.transform = `translate(${dx}px, ${dy}px)`;
  }

  /** 卡片中央死区宽度（竖条，约一个汉字）：ghost 中心线压入时不改变让位状态 */
  const CARD_DEAD_ZONE_W = 22;

  /** 让位判定（与动画解耦，用槽位矩形的文档坐标）：按 ghost 中心点定位所在槽位。
   *  返回 "keep"（保持当前让位状态，不回位）或有效目标 { name, side }：
   *  - 中心点未命中任何槽位（空白/gap）→ "keep"
   *  - 命中源自己的占位槽位 → "keep"
   *  - 命中槽位中央死区 → "keep"
   *  - 命中槽位死区左侧（卡片左半）→ { name, side:'left' }（该卡往右挤）
   *  - 命中槽位死区右侧（卡片右半）→ { name, side:'right' }（该卡往左挤）
   *  拖拽全程让位状态锁定：只有进入有效区才更新目标，防「经过死区归位再挤开」的闪烁。 */
  function ghostTarget(): { name: string; side: "left" | "right" } | "keep" {
    const g = ghostRef.current;
    if (!g) return "keep";
    const viewEl = viewRef.current;
    const sl = viewEl?.scrollLeft ?? 0;
    const st = viewEl?.scrollTop ?? 0;
    // ghost 中心点（文档坐标）
    const centerX = g.curX + sl - g.offX + g.w / 2;
    const centerY = g.curY + st - g.offY + g.h / 2;
    let hit: { name: string; rect: DocRect } | null = null;
    for (const [name, r] of slotRectsRef.current) {
      if (centerX >= r.left && centerX < r.right && centerY >= r.top && centerY < r.bottom) {
        hit = { name, rect: r };
        break;
      }
    }
    if (!hit) return "keep"; // 空白/gap：保持现状
    const { name, rect } = hit;
    if (name === dragName) return "keep"; // 自己占位：保持现状
    const cardCx = (rect.left + rect.right) / 2;
    if (Math.abs(centerX - cardCx) <= CARD_DEAD_ZONE_W / 2) return "keep"; // 死区：保持现状
    return { name, side: centerX < cardCx ? "left" : "right" };
  }

  /** 销毁幽灵卡片（全量清除，防残留悬空） */
  function destroyGhost() {
    document.querySelectorAll(".char-ghost").forEach((el) => el.remove());
    ghostRef.current = null;
  }

  // 全局 mousemove / mouseup：拖拽判定 + 悬停目标识别 + 放下提交
  useEffect(() => {
    function cleanup() {
      dragStartRef.current = null;
      document.body.classList.remove("char-dragging");
      destroyGhost();
    }

    function onMove(e: MouseEvent) {
      const st = dragStartRef.current;
      if (!st) return;
      if (!dragName) {
        // 未进入拖拽模式：移动超过阈值才判定为拖拽（否则视为点击）
        const dist = Math.hypot(e.clientX - st.x, e.clientY - st.y);
        if (dist > 6) {
          setDragName(st.name);
          document.body.classList.add("char-dragging");
          // 用按下位置创建幽灵卡片（offX/offY 按真实抓取点计算，防 15px 漂移）
          createGhost(st.name, st.x, st.y);
        }
        return;
      }
      // 拖拽中：幽灵跟手 + 槽位/死区/方向判定
      moveGhost(e.clientX, e.clientY);
      const t = ghostTarget();
      // "keep"（死区/自己占位/空白）：保持当前让位状态不变——拖拽全程锁定，
      // 被挤开的卡片不回位，只有进入新的有效区才更新目标（防高速移动闪烁）
      if (t === "keep") return;
      const prev = dragTargetRef.current;
      // 判定结果与当前一致则不更新（减少无谓渲染）
      if (prev && prev.name === t.name && prev.side === t.side) return;
      dragTargetRef.current = t; // ref 同步更新（onUp 依赖它）
      setDragTarget(t);
    }

    function onUp() {
      const wasDragging = !!dragName;
      const source = dragName;
      // 松手直接采用最后一次判定（ref 镜像）——所见即所得
      const target = dragTargetRef.current;
      cleanup();
      dragTargetRef.current = null;
      setDragName(null);
      setDragTarget(null);
      if (!wasDragging) return; // 没有进入拖拽模式（普通点击），交给 click 处理
      // 拖拽结束后短暂屏蔽 click，避免误触发进入详情页
      setJustDragged(true);
      window.setTimeout(() => setJustDragged(false), 300);
      if (source && target) {
        commitDragOrder(source, target);
      }
    }

    // 注：不监听 document mouseleave——WebView2/CDP 环境下它会误触发并中断拖拽
    // （cleanup 销毁幽灵导致拖拽失效）。移出窗口后回到窗口时 mousemove 会继续判定，
    // mouseup 挂在 window 上在窗口内松手也能收到，无需此保险。

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      // 注意：这里不销毁 ghost —— dragName 变化触发 effect 重绑时，
      // 刚创建的幽灵卡片会被误删（ghost 生命周期由 onUp/组件卸载管理）
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dragName, charOrder, groups]);

  // 组件卸载时销毁幽灵卡片
  useEffect(() => () => destroyGhost(), []);

  // FLIP 让位动画：卡片因预览顺序变化而重排时，从旧位置平滑滑到新位置
  // 关键：判定用的「槽位矩形」在这里测量（纯布局位置，先清掉动画残留的 transform），
  // 与 FLIP 动画完全解耦——否则动画中的位置会反馈进判定，造成来回震荡（乱闪）。
  useLayoutEffect(() => {
    const animating = !!dragName || justDragged;
    // 作废上一轮的统一清理 timer，并清掉所有残留内联样式
    // （同步序列：清→测→写反向，都在浏览器渲染前完成，无视觉跳变）
    if (flipTimerRef.current) window.clearTimeout(flipTimerRef.current);
    cardRefs.current.forEach((el) => {
      el.style.transition = "none";
      el.style.transform = "";
    });
    // 测量本轮槽位（文档坐标 = 视口坐标 + .view 滚动偏移；滚动不影响文档坐标，
    // 只有布局变化才需要重测，解决滚动后判定错位）
    const viewEl = viewRef.current;
    const sl = viewEl?.scrollLeft ?? 0;
    const st = viewEl?.scrollTop ?? 0;
    const slotRects = new Map<string, DocRect>();
    cardRefs.current.forEach((el, name) => {
      const r = el.getBoundingClientRect();
      slotRects.set(name, {
        left: r.left + sl,
        top: r.top + st,
        right: r.right + sl,
        bottom: r.bottom + st,
        width: r.width,
        height: r.height,
      });
    });
    slotRectsRef.current = slotRects;

    if (!animating) {
      // 非拖拽渲染：清样式恢复常态，只更新快照
      cardRefs.current.forEach((el) => {
        el.style.transition = "";
      });
      prevRects.current = slotRects;
      return;
    }

    // FLIP：位置变化（相对上一轮槽位）的卡片滑过去（源卡片隐身，不动画）
    cardRefs.current.forEach((el, name) => {
      if (name === dragName) return;
      const next = slotRects.get(name)!;
      const prev = prevRects.current.get(name);
      if (!prev) return;
      const dx = prev.left - next.left;
      const dy = prev.top - next.top;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
      el.style.transform = `translate(${dx}px, ${dy}px)`;
      requestAnimationFrame(() => {
        el.style.transition = "transform 0.3s cubic-bezier(0.25, 0.8, 0.35, 1)";
        el.style.transform = "";
      });
    });
    // 统一清理（新一轮 FLIP 会作废此 timer，避免竞态残留）
    flipTimerRef.current = window.setTimeout(() => {
      cardRefs.current.forEach((el) => {
        el.style.transition = "";
        el.style.transform = "";
      });
    }, 380);
    prevRects.current = slotRects;
  });

  return (
    <div className="view" ref={viewRef}>
      <div className="char-header-panel">
        <div className="char-header-top">
          <div>
            <h2>角色列表</h2>
            <div className="subtitle">
              当前显示 {visibleGroups.length} / {groups.length} 个角色，合计 {totalMods} 个
              Mod · {totalSkins} 款皮肤
            </div>
          </div>
          <div className="char-header-actions">
            <button className="panel-btn" onClick={onPickArchives}>
              {pakMode ? "📦 导入压缩包" : "📦 批量导入"}
            </button>
            {pakMode && onPickFolder && (
              <button className="panel-btn" onClick={onPickFolder} title="选择已解压的 Mod 文件夹导入">
                📁 导入文件夹
              </button>
            )}
            {supportsEff && effConfigured && onImportEffArchive && (
              <button className="panel-btn eff-import-btn" onClick={onImportEffArchive} title="把 zip / 7z / rar 压缩包导入 EFF 仓库（自动识别角色，目录联接启停）">
                ＋ EFF 压缩包
              </button>
            )}
            {supportsEff && effConfigured && onImportEffFolder && (
              <button className="panel-btn eff-import-btn" onClick={onImportEffFolder} title="把已解压的 EFF Mod 文件夹导入 EFF 仓库（自动识别角色）">
                📁 EFF 文件夹
              </button>
            )}
            <button
              className="panel-btn"
              disabled={pakMode}
              onClick={onOpenPack}
              title="导入带 Mods/角色/具体Mod 结构的整合包"
            >
              🧩 整合包导入
            </button>
            <button className="panel-btn repair" disabled title="开发中，敬请期待">
              🛠 修复 Mod
            </button>
            <button className="panel-btn" onClick={onRefreshAll}>
              刷新 / 整理
            </button>
          </div>
        </div>

        <div className="char-toolbar">
          <div className="search-box char-search">
            <span className="search-icon">🔍</span>
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索角色名 / 英文 / 拼音首字母..."
            />
          {search && (
            <button className="search-clear" onClick={() => setSearch("")}>
              ✕
            </button>
          )}
        </div>

        <div className="filter-group">
          <span className="group-label">显示</span>
          {(
            [
              ["hasMods", "有内容"],
              ["all", "全部角色"],
              ["hasEnabled", "启用中"],
              ["hasUpdates", checkingUpdates ? "检测中…" : "有更新"],
              ...(gameId === "endfield"
                ? [["dual", "双加载器"] as ["dual", string]]
                : []),
            ] as [string, string][]
          ).map(([k, label]) => (
            <button
              key={k}
              disabled={pakMode && (k === "hasUpdates" || k === "dual")}
              className={`sort-chip ${filter === k ? "active" : ""} ${k === "dual" ? "dual-chip" : ""}`}
              onClick={() => {
                setFilter(k as typeof filter);
                localStorage.setItem("qaqm.characterFilter", k);
                if (k === "hasUpdates") onCheckUpdates();
              }}
              title={k === "dual"
                ? "显示同时启用了 XXMI 与 EFF Mod 的角色（该组合可能导致游戏崩溃）"
                : k === "hasUpdates"
                  ? "显示检测到有新版本的市场安装 Mod"
                  : undefined}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="filter-group">
          <span className="group-label">排序</span>
          {(
            [
              ["recent", "常用"],
              ["mods", "Mod 数量"],
              ["name", "名称"],
              ["custom", "自定义"],
            ] as const
          ).map(([k, label]) => (
            <button
              key={k}
              className={`sort-chip ${sortBy === k ? "active" : ""}`}
              onClick={() => {
                setSortBy(k);
                localStorage.setItem("qaqm.characterSort", k);
              }}
              title={k === "custom" ? "按手动拖拽的顺序排列（此排序下可拖拽卡片调整顺序）" : undefined}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      </div>

      <div
        className={`char-grid ${sortBy === "custom" ? "char-custom" : ""}`}
        style={{ "--card-w": `${cardSize}px` } as React.CSSProperties}
      >
        {/* 新增角色卡片（置于最前） */}
        {addingChar ? (
          <div className="char-card char-card-add editing">
            <input
              autoFocus
              className="add-char-input"
              value={newCharName}
              onChange={(e) => setNewCharName(e.target.value)}
              placeholder="角色名称"
              maxLength={40}
              onBlur={() => {
                setAddingChar(false);
                setNewCharName("");
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  commitAdd();
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  setAddingChar(false);
                  setNewCharName("");
                }
              }}
            />
            <span className="add-char-hint">回车创建 · Esc 取消</span>
          </div>
        ) : (
          <div
            className="char-card char-card-add"
            onClick={() => {
              setAddingChar(true);
              setNewCharName("");
            }}
          >
            <span className="add-char-plus">＋</span>
            <span className="add-char-label">新增角色</span>
          </div>
        )}

        {visibleGroups.map((g) => {
          const skins = findCharacterSkins(skinsCatalog, gameId, g.name);
          return (
            <div
              key={g.name}
              ref={(el) => {
                if (el) cardRefs.current.set(g.name, el);
                else cardRefs.current.delete(g.name);
              }}
              className={`char-card ${g.name === selectedChar ? "active" : ""} ${
                dragName === g.name ? "dragging" : ""
              }`}
              onMouseDown={(e) => handleCardMouseDown(e, g.name)}
              onClick={() => {
                if (justDragged) return;
                if (editing !== g.name) onSelect(g.name);
              }}
            >
              <div className="char-cover">
                {(() => {
                  const updCount = g.mods.filter((m) => updateKeys.includes(m.rel_path)).length;
                  const effOn = g.mods.some((m) => m.loader === "eff" && m.enabled);
                  const xxmiOn = g.mods.some((m) => (m.loader || "xxmi") !== "eff" && m.enabled);
                  return (
                    <>
                      {updCount > 0 ? (
                        <span className="char-update-badge" title={`${updCount} 个 Mod 有新版本`}>
                          ⬆ {updCount}
                        </span>
                      ) : null}
                      {effOn && xxmiOn && (
                        <span
                          className="char-conflict-badge"
                          title="该角色同时启用了 XXMI 与 EFF 的 Mod，同时生效可能导致游戏崩溃"
                        >
                          ⚠ 双加载器
                        </span>
                      )}
                    </>
                  );
                })()}
                <Cover
                  key={`${g.name}-${g.cover}-${coverBust[g.name] || 0}`}
                  basePath={modsPath}
                  character={g.name}
                  cover={g.cover}
                  bust={coverBust[g.name]}
                  gameId={gameId}
                />

                {/* 更换封面按钮（悬浮显示） */}
                <button
                  disabled={!!coverBusy}
                  className="cover-edit-btn"
                  title="更换角色封面（自动保存为 _cover.png）"
                  onClick={(e) => {
                    e.stopPropagation();
                    handlePickCover(g.name);
                  }}
                >
                  {coverBusy === g.name ? "…" : "📷"}
                </button>

                {/* 左下角：皮肤数量 */}
                <span className="cover-badge skin" title="官方皮肤数量">
                  <span className="badge-icon">👕</span>
                  {skins.length}
                </span>
                {/* 右下角：Mod 数量 */}
                <span className="cover-badge mod" title={`${g.enabled_count} 启用 / ${g.total_count} 总数`}>
                  <span className="badge-icon">📦</span>
                  {g.enabled_count}/{g.total_count}
                </span>
              </div>

              {editing === g.name ? (
                <input
                  className="char-name-input"
                  autoFocus
                  value={editValue}
                  onChange={(e) => setEditValue(e.target.value)}
                  onClick={(e) => e.stopPropagation()}
                  onBlur={() => setEditing("")}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitEdit();
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      setEditing("");
                    }
                  }}
                  maxLength={40}
                />
              ) : (
                <div className="char-card-name">
                  <span className="name-text">{g.name}</span>
                  <button
                    className="name-edit-btn"
                    title="重命名角色"
                    onClick={(e) => {
                      e.stopPropagation();
                      startEdit(g.name);
                    }}
                  >
                    ✏️
                  </button>
                </div>
              )}
            </div>
          );
        })}

        {visibleGroups.length === 0 && query && (
          <div className="empty-hint char-search-empty">
            没有匹配「{search}」的角色
          </div>
        )}
      </div>
    </div>
  );
}

// ===== 角色详情视图（仿 QAQM：中栏 Mod 列表 + 右栏详情） =====
function CharacterDetailView({
  group,
  allCharacterNames,
  gameId,
  skinsCatalog,
  modsPath,
  onToggle,
  onExclusiveToggle,
  singleMode,
  onSingleModeChange,
  onImport,
  onBack,
  busy,
  onRefresh,
  galleryCardSize,
  setMsg,
  setError,
  supportsEff = false,
  effConfigured = false,
  onImportEffArchive,
  onImportEffFolder,
}: {
  group: CharacterGroup;
  /** 全部角色名（Mod 移动的目标选择列表） */
  allCharacterNames: string[];
  gameId: string;
  skinsCatalog: Record<string, { characters: any[] }>;
  modsPath: string;
  onToggle: (m: ModEntry) => Promise<void> | void;
  onExclusiveToggle: (m: ModEntry) => Promise<void>;
  singleMode: boolean;
  onSingleModeChange: (next: boolean) => void;
  onImport: () => void;
  onBack: () => void;
  busy: boolean;
  onRefresh: () => Promise<void> | void;
  galleryCardSize: number;
  setMsg: (s: string) => void;
  setError: (s: string) => void;
  /** 终末地：是否支持 EFF 加载器 */
  supportsEff?: boolean;
  /** 终末地：是否已配置 EFF 仓库 */
  effConfigured?: boolean;
  /** 终末地：导入 EFF 压缩包 */
  onImportEffArchive?: () => void;
  /** 终末地：导入 EFF 文件夹 */
  onImportEffFolder?: () => void;
}) {
  const [selectedKey, setSelectedKey] = useState<string>("");
  const [dragOver, setDragOver] = useState(false);
  const [coverBust, setCoverBust] = useState(Date.now());
  const [saveMsg, setSaveMsg] = useState("");
  const [saving, setSaving] = useState(false);
  const [search, setSearch] = useState("");
  const [sortBy, setSortBy] = useState<"name" | "status" | "time" | "custom">("name");
  // Mod 移动（装错角色的纠正）：来源 mod + 目标角色
  const [moving, setMoving] = useState<ModEntry | null>(null);
  const [moveTarget, setMoveTarget] = useState("");
  const [moveBusy, setMoveBusy] = useState(false);
  const [builtinCharacterNames, setBuiltinCharacterNames] = useState<string[]>([]);
  const rowTogglePending = useRef(false);

  // EFF 仓库里只有有内容的角色才有文件夹，移动目标需额外列出内置角色名
  useEffect(() => {
    if (!supportsEff) return;
    let alive = true;
    invoke<string[]>("get_builtin_characters", { gameId })
      .then((names) => alive && setBuiltinCharacterNames(names))
      .catch(() => alive && setBuiltinCharacterNames([]));
    return () => { alive = false; };
  }, [supportsEff, gameId]);

  const moveTargets = moving?.loader === "eff"
    ? Array.from(new Set([...allCharacterNames, ...builtinCharacterNames]))
    : allCharacterNames;

  async function handleMoveMod() {
    if (!moving || !moveTarget) return;
    setMoveBusy(true);
    try {
      if (moving.loader === "eff") {
        await invoke("eff_move_mod", {
          id: "endfield",
          fromCharacter: moving.character,
          name: moving.folder_name,
          toCharacter: moveTarget,
        });
        setMsg(`已移动到 ${moveTarget}`);
      } else {
        const newRel = await invoke<string>("move_mod", {
          fromCharacter: moving.character,
          folderName: moving.folder_name,
          toCharacter: moveTarget,
        });
        setMsg(`已移动到 ${moveTarget}（${newRel}）`);
      }
      setMoving(null);
      setMoveTarget("");
      setSelectedKey("");
      onRefresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setMoveBusy(false);
    }
  }

  // 备注 / 置顶 / 快捷键
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [pinned, setPinned] = useState<string[]>([]);
  const [hotkeys, setHotkeys] = useState<ModHotkey[] | null>(null);
  const [editingNote, setEditingNote] = useState(false);
  const [noteDraft, setNoteDraft] = useState("");
  const [renamingMod, setRenamingMod] = useState(false);
  const [renameModVal, setRenameModVal] = useState("");
  // 快捷键编辑：section + 已捕获的新按键
  const [hkEditing, setHkEditing] = useState<{ section: string; desc: string } | null>(null);
  const [hkCaptured, setHkCaptured] = useState("");

  // 当前选中的 Mod（key = rel_path，XXMI 与 EFF 同名也不会冲突）
  const selected = group.mods.find((m) => m.rel_path === selectedKey);
  const selectedIsEff = selected?.loader === "eff";
  const selRel = selected && !selectedIsEff ? selected.rel_path : "";
  const selNote = notes[selRel] || "";
  const selPinned = pinned.includes(selRel);

  // 快捷键随选中 mod 加载（EFF Mod 由 mod.ini 控制，不解析）
  useEffect(() => {
    // 刷新/移动后 selectedKey 可能暂时失效（selected 为 undefined），避免解引用
    if (!selected || !selectedKey || selectedIsEff) {
      setHotkeys(null);
      return;
    }
    let alive = true;
    invoke<ModHotkey[]>("get_mod_hotkeys", {
      character: group.name,
      modName: selected.name,
    })
      .then((list) => alive && setHotkeys(list))
      .catch(() => alive && setHotkeys([]));
    return () => {
      alive = false;
    };
  }, [group.name, selectedKey, selectedIsEff, selected, coverBust]);

  // 快捷键捕获：编辑模式下拦截键盘输入（QAQM 同款映射）
  useEffect(() => {
    if (!hkEditing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setHkEditing(null);
        setHkCaptured("");
        return;
      }
      if (e.key === "Enter" && hkCaptured) {
        saveHotkey();
        return;
      }
      const parts: string[] = [];
      if (e.ctrlKey) parts.push("ctrl");
      if (e.altKey) parts.push("alt");
      if (e.shiftKey) parts.push("shift");
      const key = e.key.toUpperCase();
      if (key !== "CONTROL" && key !== "ALT" && key !== "SHIFT") {
        const keyMap: Record<string, string> = {
          F1: "F1", F2: "F2", F3: "F3", F4: "F4", F5: "F5", F6: "F6",
          F7: "F7", F8: "F8", F9: "F9", F10: "F10", F11: "F11", F12: "F12",
          ESCAPE: "Esc", ENTER: "Enter", TAB: "Tab", BACKSPACE: "Backspace",
          DELETE: "Delete", ARROWUP: "Up", ARROWDOWN: "Down",
          ARROWLEFT: "Left", ARROWRIGHT: "Right",
          HOME: "Home", END: "End", PAGEUP: "PageUp", PAGEDOWN: "PageDown",
          INSERT: "Insert", SPACE: "Space", " ": "Space",
        };
        parts.push(key.length === 1 ? key : keyMap[key] || key);
      }
      if (parts.length > 0) setHkCaptured(parts.join(" + "));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hkEditing, hkCaptured, selectedKey]);

  async function saveHotkey() {
    if (!hkEditing || !hkCaptured || !selected || selectedIsEff) return;
    const formatted = hkCaptured.replace(/\s*\+\s*/g, " ");
    try {
      await invoke("set_mod_hotkey", {
        character: group.name,
        modName: selected.name,
        section: hkEditing.section,
        newKey: formatted,
      });
      setSaveMsg(`快捷键已保存：${hkEditing.desc} → ${hkCaptured}`);
      setHkEditing(null);
      setHkCaptured("");
      setCoverBust(Date.now()); // 触发快捷键重载
    } catch (e) {
      setSaveMsg(`快捷键保存失败：${String(e)}`);
    }
  }

  async function handleTogglePin() {
    if (!selected || selectedIsEff) return;
    try {
      const now = await invoke<boolean>("toggle_mod_pin", {
        character: group.name,
        modName: selected.name,
      });
      setPinned((prev) => {
        const next = prev.filter((p) => p !== selRel);
        if (now) next.push(selRel);
        return next;
      });
    } catch (e) {
      setSaveMsg(`置顶失败：${String(e)}`);
    }
  }

  async function handleRenameModCommit() {
    const newName = renameModVal.trim();
    setRenamingMod(false);
    if (!newName || !selected || selectedIsEff || newName === selected.name) return;
    try {
      await invoke<string>("rename_mod", {
        character: group.name,
        oldName: selected.name,
        newName,
      });
      setSelectedKey(`${group.name}/${newName}`);
      setSaveMsg(`已重命名为「${newName}」`);
      onRefresh();
    } catch (e) {
      setSaveMsg(`重命名失败：${String(e)}`);
    }
  }

  function saveNote() {
    if (!selected || selectedIsEff) return;
    setEditingNote(false);
    invoke("set_mod_note", {
      character: group.name,
      modName: selected.name,
      note: noteDraft,
    })
      .then(() => {
        setNotes((prev) => {
          const next = { ...prev };
          if (noteDraft.trim()) next[selRel] = noteDraft;
          else delete next[selRel];
          return next;
        });
      })
      .catch((e) => setSaveMsg(`备注保存失败：${String(e)}`));
  }
  const [deleting, setDeleting] = useState<ModEntry | null>(null);
  // 视图模式：列表 / 画廊（QAQM 式，详情页内切换，记忆到 localStorage）
  const [viewMode, setViewMode] = useState<"list" | "gallery">(() =>
    localStorage.getItem("qaqm.viewMode") === "gallery" ? "gallery" : "list"
  );

  // 外观分区
  const [sections, setSections] = useState<CharacterSection[]>([]);
  const [activeSection, setActiveSection] = useState<string>("base");
  const [addingSection, setAddingSection] = useState(false);
  const [newSectionName, setNewSectionName] = useState("");
  const [modSections, setModSections] = useState<Record<string, string>>({});
  const officialSkins = findCharacterSkins(skinsCatalog, gameId, group.name);

  useEffect(() => {
    (async () => {
      try {
        const list = await invoke<CharacterSection[]>("list_sections", {
          character: group.name,
        });
        setSections(list);
        const map = await invoke<Record<string, string>>("get_mod_sections");
        setModSections(map);
        const [noteMap, pinnedList] = await Promise.all([
          invoke<Record<string, string>>("get_mod_notes"),
          invoke<string[]>("get_pinned_mods"),
        ]);
        setNotes(noteMap);
        setPinned(pinnedList);
      } catch {
        setSections([]);
      }
    })();
    setActiveSection("base");
  }, [group.name]);

  // 把某个 Mod 移动到分区
  async function handleSetSection(m: ModEntry, sectionId: string) {
    try {
      await invoke("set_mod_section", {
        character: group.name,
        modName: m.name,
        sectionId,
      });
      setModSections((prev) => {
        const next = { ...prev };
        if (sectionId === "base" || !sectionId) delete next[m.rel_path];
        else next[m.rel_path] = sectionId;
        return next;
      });
    } catch (e) {
      setSaveMsg(`设置分区失败：${String(e)}`);
    }
  }


  // 当前分区下的 Mod
  const sectionMods = group.mods.filter((m) => {
    const sec = modSections[m.rel_path];
    if (activeSection === "base") return !sec;
    return sec === activeSection;
  });

  // 「原角色」分区的统计（未归属任何自定义分区的 Mod）
  const baseMods = group.mods.filter((m) => !modSections[m.rel_path]);
  const baseEnabled = baseMods.filter((m) => m.enabled).length;

  const sectionSubmittingRef = useRef(false);

  async function handleAddSection() {
    if (sectionSubmittingRef.current) return;
    const name = newSectionName.trim();
    if (!name) {
      setAddingSection(false);
      setNewSectionName("");
      return;
    }
    sectionSubmittingRef.current = true;
    setAddingSection(false);
    setNewSectionName("");
    try {
      const created = await invoke<CharacterSection>("add_section", {
        character: group.name,
        name,
      });
      setSections((prev) => [...prev, created]);
      setActiveSection(created.id);
    } catch (e) {
      setSaveMsg(`新增分类失败：${String(e)}`);
    } finally {
      sectionSubmittingRef.current = false;
    }
  }

  async function handleDeleteSection(id: string) {
    try {
      await invoke("delete_section", { id });
      setSections((prev) => prev.filter((s) => s.id !== id));
      setModSections((prev) =>
        Object.fromEntries(Object.entries(prev).filter(([, secId]) => secId !== id)),
      );
      if (activeSection === id) setActiveSection("base");
    } catch (e) {
      setSaveMsg(`删除分类失败：${String(e)}`);
    }
  }

  // 默认选中第一个启用中的 mod，否则第一个
  useEffect(() => {
    if (group.mods.length === 0) {
      setSelectedKey("");
      return;
    }
    if (!group.mods.some((m) => m.rel_path === selectedKey)) {
      const firstEnabled = group.mods.find((m) => m.enabled) || group.mods[0];
      setSelectedKey(firstEnabled.rel_path);
    }
  }, [group]);

  // 加载器筛选（仅终末地显示）
  const [loaderFilter, setLoaderFilter] = useState<"all" | "xxmi" | "eff">("all");

  // 过滤 + 排序
  const visibleMods = (() => {
    let list = sectionMods;
    if (loaderFilter !== "all") {
      list = list.filter((m) => (m.loader || "xxmi") === loaderFilter);
    }
    const q = search.trim().toLowerCase();
    if (q) {
      list = list.filter(
        (m) =>
          m.name.toLowerCase().includes(q) ||
          m.folder_name.toLowerCase().includes(q)
      );
    }
    const sorted = [...list];
    const pinRank = (m: ModEntry) => (pinned.includes(`${group.name}/${m.name}`) ? 0 : 1);
    if (sortBy === "name") {
      sorted.sort((a, b) => pinRank(a) - pinRank(b) || a.name.localeCompare(b.name, "zh"));
    } else if (sortBy === "status") {
      sorted.sort(
        (a, b) =>
          pinRank(a) - pinRank(b) ||
          Number(b.enabled) - Number(a.enabled) ||
          a.name.localeCompare(b.name)
      );
    } else if (sortBy === "time") {
      sorted.sort((a, b) => pinRank(a) - pinRank(b) || b.modified - a.modified);
    }
    // custom 模式保持后端返回顺序，仅置顶提前
    if (sortBy === "custom") {
      sorted.sort((a, b) => pinRank(a) - pinRank(b));
    }
    return sorted;
  })();

  // 切换启用状态（单选模式下自动互斥）
  async function handleRowToggle(m: ModEntry) {
    if (rowTogglePending.current) return;
    rowTogglePending.current = true;
    try {
      if (singleMode && !m.enabled) {
        await onExclusiveToggle(m);
        return;
      }
      await onToggle(m);
    } finally {
      rowTogglePending.current = false;
    }
  }

  async function handleOpenFolder(m: ModEntry) {
    try {
      await invoke("open_mod_folder", { character: group.name, folderName: m.folder_name });
    } catch (e) {
      setSaveMsg(`打开失败：${String(e)}`);
    }
  }

  async function handleConfirmDelete() {
    if (!deleting) return;
    const target = deleting;
    setDeleting(null);
    try {
      if (target.loader === "eff") {
        await invoke("eff_delete_mod", {
          id: "endfield",
          character: target.character,
          name: target.folder_name,
        });
      } else {
        await invoke("delete_mod", {
          character: group.name,
          folderName: target.folder_name,
        });
      }
      setMsg(`「${target.name}」已移到回收站`);
      if (selectedKey === target.rel_path) setSelectedKey("");
      onRefresh();
    } catch (e) {
      setError(`删除失败：${String(e)}`);
    }
  }

  // 把图片写入 mod 目录作为 _cover.png（XXMI）或 EFF 仓库 Mod 目录的 _cover.png
  async function applyImage(blob: Blob) {
    if (!selected || saving) return;
    setSaving(true);
    setSaveMsg("");
    try {
      const buf = await blob.arrayBuffer();
      const b64 = arrayBufferToBase64(buf);
      if (selectedIsEff) {
        await invoke<string>("eff_save_cover", {
          id: "endfield",
          character: selected.character,
          name: selected.folder_name,
          base64Data: b64,
        });
      } else {
        await invoke<string>("save_mod_cover", {
          character: group.name,
          folderName: selected.folder_name,
          base64Data: b64,
        });
      }
      setCoverBust(Date.now());
      setSaveMsg("预览图已更新");
      onRefresh();
    } catch (e) {
      setSaveMsg(`保存失败：${String(e)}`);
    } finally {
      setSaving(false);
    }
  }

  // 全局粘贴监听（Ctrl+V 图片）
  useEffect(() => {
    function onPaste(e: ClipboardEvent) {
      if (!selected) return;
      const items = e.clipboardData?.items;
      if (!items) return;
      for (let i = 0; i < items.length; i++) {
        const item = items[i];
        if (item.type.startsWith("image/")) {
          const blob = item.getAsFile();
          if (blob) {
            e.preventDefault();
            applyImage(blob);
          }
          break;
        }
      }
    }
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [selected, saving]);

  return (
    <div className="detail-layout">
      {/* 中栏：Mod 列表 */}
      <div className="detail-main">
        <div className="detail-header">
          <button className="back-btn" onClick={onBack} title="返回角色一览">
            ←
          </button>
          <h2>{group.name}</h2>
          <span className="header-tag">原角色</span>
          <div className="detail-header-right">
            <label className="single-mode-toggle" title="开启后，同一角色下只能启用一个 Mod，启用另一个会自动禁用其他的">
              <span>单选模式</span>
              <label className="switch" onClick={(e) => e.stopPropagation()}>
                <input
                  type="checkbox"
                  checked={singleMode}
                  onChange={(e) => onSingleModeChange(e.target.checked)}
                />
                <span className="slider" />
              </label>
            </label>
            <button
              className="gallery-btn"
              onClick={() => {
                const next = viewMode === "list" ? "gallery" : "list";
                setViewMode(next);
                localStorage.setItem("qaqm.viewMode", next);
              }}
              title={viewMode === "list" ? "切换到画廊视图（以大图卡片展示 Mod）" : "切回列表视图"}
            >
              {viewMode === "list" ? "🖼 进入画廊" : "☰ 进入列表"}
            </button>
            {supportsEff && effConfigured && onImportEffArchive && (
              <button className="gallery-btn eff-import-btn" onClick={onImportEffArchive} title="把 zip / 7z / rar 压缩包导入 EFF 仓库（自动识别角色）">
                ＋ EFF 压缩包
              </button>
            )}
            {supportsEff && effConfigured && onImportEffFolder && (
              <button className="gallery-btn eff-import-btn" onClick={onImportEffFolder} title="把已解压的 EFF Mod 文件夹导入 EFF 仓库">
                📁 EFF 文件夹
              </button>
            )}
            <button className="primary" onClick={onImport} disabled={busy}>
              {busy ? "导入中…" : "＋ 导入 Mod"}
            </button>
          </div>
        </div>

        {/* 外观分区 */}
        <div className="sections-bar">
          <div className="sections-head">
            <span className="sections-title">外观分区</span>
            <span className="sections-meta">
              {officialSkins.length} 款官方皮肤 · {1 + officialSkins.length + sections.length} 个分区
            </span>
            <span className="sections-hint">切换仅筛选显示，不会自动启停</span>
          </div>
          <div className="sections-list">
            {/* 默认分区：原角色 */}
            <div
              className={`section-card ${activeSection === "base" ? "active" : ""}`}
              onClick={() => setActiveSection("base")}
            >
              <div className="section-cover">
                {group.cover ? (
                  <Cover basePath={modsPath} character={group.name} cover={group.cover} gameId={gameId} />
                ) : (
                  <span className="section-cover-placeholder">原</span>
                )}
              </div>
              <div className="section-info">
                <div className="section-name">原角色</div>
                <div className="section-en">Original</div>
                <div className="section-stat">
                  {baseEnabled} 启用 · {baseMods.length} Mod
                </div>
              </div>
            </div>

            {/* 官方皮肤分区（QAQM 内置数据） */}
            {officialSkins.map((skin) => {
              const secMods = group.mods.filter(
                (m) => modSections[m.rel_path] === skin.sectionId
              );
              const secEnabled = secMods.filter((m) => m.enabled).length;
              return (
                <div
                  key={skin.sectionId}
                  className={`section-card ${activeSection === skin.sectionId ? "active" : ""}`}
                  onClick={() => setActiveSection(skin.sectionId)}
                  title={skin.nameEn || skin.nameZh}
                >
                  <div className="section-cover">
                    {skin.image ? (
                      <img src={skin.image} alt={skin.nameZh} className="cover-img" />
                    ) : (
                      <span className="section-cover-placeholder">皮</span>
                    )}
                  </div>
                  <div className="section-info">
                    <div className="section-name">{skin.nameZh}</div>
                    <div className="section-en">{skin.nameEn || "官方皮肤"}</div>
                    <div className="section-stat">
                      {secEnabled} 启用 · {secMods.length} Mod
                    </div>
                  </div>
                </div>
              );
            })}

            {/* 自定义分区 */}
            {sections.map((s) => {
              const secMods = group.mods.filter((m) => modSections[m.rel_path] === s.id);
              const secEnabled = secMods.filter((m) => m.enabled).length;
              return (
                <div
                  key={s.id}
                  className={`section-card ${activeSection === s.id ? "active" : ""}`}
                  onClick={() => setActiveSection(s.id)}
                >
                  <div className="section-cover">
                    <span className="section-cover-placeholder">＋</span>
                  </div>
                  <div className="section-info">
                    <div className="section-name">{s.name}</div>
                    <div className="section-en">自定义</div>
                    <div className="section-stat">
                      {secEnabled} 启用 · {secMods.length} Mod
                    </div>
                  </div>
                  <button
                    className="section-del"
                    title="删除此分类"
                    onClick={(e) => {
                      e.stopPropagation();
                      handleDeleteSection(s.id);
                    }}
                  >
                    ✕
                  </button>
                </div>
              );
            })}

            {/* 新增分区 */}
            {addingSection ? (
              <div className="section-card adding">
                <input
                  autoFocus
                  value={newSectionName}
                  onChange={(e) => setNewSectionName(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleAddSection();
                    }
                    if (e.key === "Escape") {
                      setAddingSection(false);
                      setNewSectionName("");
                    }
                  }}
                  onBlur={handleAddSection}
                  placeholder="分类名称"
                  maxLength={20}
                />
              </div>
            ) : (
              <button
                className="section-add"
                onClick={() => {
                  setAddingSection(true);
                  setNewSectionName("");
                }}
              >
                <span className="add-plus">＋</span>
                <span className="add-title">新增分区</span>
                <span className="add-sub">名称与封面自定义</span>
              </button>
            )}
          </div>
        </div>

        {/* 搜索 + 排序 */}
        <div className="detail-toolbar">
          <div className="search-box">
            <span className="search-icon">🔍</span>
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索 Mod 名称…"
            />
            {search && (
              <button className="search-clear" onClick={() => setSearch("")}>
                ✕
              </button>
            )}
          </div>
          <div className="sort-group">
            <span className="sort-label">排序</span>
            {(
              [
                ["name", "名称"],
                ["status", "状态"],
                ["time", "时间"],
                ["custom", "自定义"],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                className={`sort-chip ${sortBy === key ? "active" : ""}`}
                onClick={() => setSortBy(key)}
              >
                {label}
              </button>
            ))}
          </div>
          {supportsEff && effConfigured && (
            <div className="sort-group">
              <span className="sort-label">加载器</span>
              {(
                [
                  ["all", "全部"],
                  ["xxmi", "XXMI"],
                  ["eff", "EFF"],
                ] as const
              ).map(([key, label]) => (
                <button
                  key={key}
                  className={`sort-chip ${loaderFilter === key ? "active" : ""}`}
                  onClick={() => setLoaderFilter(key)}
                  title={key === "eff" ? "只显示 EFF Mod" : key === "xxmi" ? "只显示 XXMI Mod" : undefined}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
          <span className="mod-count-hint">
            {visibleMods.length} / {group.total_count}
          </span>
        </div>

        {viewMode === "list" ? (
          <div className="detail-mod-list">
            {visibleMods.map((m) => (
              <div
                key={m.rel_path}
                className={`detail-mod-row ${m.rel_path === selectedKey ? "active" : ""} ${
                  m.enabled ? "on" : "off"
                }`}
                onClick={() => setSelectedKey(m.rel_path)}
              >
                <label className="switch" onClick={(e) => e.stopPropagation()}>
                  <input type="checkbox" checked={m.enabled} onChange={() => handleRowToggle(m)} />
                  <span className="slider" />
                </label>
                <div className="row-info">
                  <div className="row-name">
                    <span className={`loader-tag ${m.loader === "eff" ? "eff" : "xxmi"}`}>
                      {m.loader === "eff" ? "EFF" : "XXMI"}
                    </span>
                    {m.name}
                    {m.suspect && (
                      <span
                        className="loader-suspect"
                        title={m.suspect === "eff"
                          ? "该文件夹内容是 EFF 格式的 Mod，但放在了 XXMI 的 Mods 目录中；可能无法被 XXMI 加载，若同角色另有 EFF Mod 同时生效可能崩溃"
                          : "该文件夹内容是 XXMI 格式的 Mod，但放在了 EFF 仓库中；EFF 无法识别 3DMigoto 结构"}
                      >
                        ⚠ 疑似{m.suspect.toUpperCase()} Mod 错放
                      </span>
                    )}
                  </div>
                  <div className="row-sub">{m.folder_name}</div>
                </div>
                <button
                  className="row-move"
                  title="移动到其它角色"
                  onClick={(e) => {
                    e.stopPropagation();
                    setMoveTarget("");
                    setMoving(m);
                  }}
                >
                  ⇄
                </button>
                <button
                  className="row-delete"
                  title="删除此 Mod（移到回收站）"
                  onClick={(e) => {
                    e.stopPropagation();
                    setDeleting(m);
                  }}
                >
                  ✕
                </button>
              </div>
            ))}

            {visibleMods.length === 0 && (
              <div className="empty-hint">
                {search ? `没有匹配「${search}」的 Mod` : "该角色下暂无 Mod"}
              </div>
            )}

            <div className="detail-drop-hint">
              <span className="drop-icon">📁</span>
              <span>点击右上角「导入 Mod」添加，或将压缩包 / Mod 文件夹拖入</span>
            </div>
          </div>
        ) : (
          /* 画廊视图：大图卡片（QAQM 式），点击选中进右栏详情 */
          <div className="detail-mod-list gallery-mode">
            <div className="gallery-grid" style={{ "--gallery-card-w": `${galleryCardSize}px` } as React.CSSProperties}>
              {visibleMods.map((m) => (
                <div
                  key={m.rel_path}
                  className={`gallery-card ${m.enabled ? "enabled" : "disabled"} ${
                    m.rel_path === selectedKey ? "selected" : ""
                  } ${m.loader === "eff" ? "eff-card" : ""}`}
                  title={m.folder_name}
                  onClick={() => setSelectedKey(m.rel_path)}
                >
                  <div className="gallery-cover">
                    {m.cover ? (
                      <Cover
                        key={`${m.rel_path}-${coverBust}`}
                        basePath={m.base_path || modsPath}
                        character={group.name}
                        cover={`${m.folder_name}/${m.cover}`}
                        bust={coverBust}
                      />
                    ) : (
                      <span className="gallery-cover-placeholder">🖼️</span>
                    )}
                    <span className={`gallery-loader-tag ${m.loader === "eff" ? "eff" : "xxmi"}`}>
                      {m.loader === "eff" ? "EFF" : "XXMI"}
                    </span>
                    {m.suspect && <span className="gallery-suspect" title="疑似加载器错放的 Mod">⚠</span>}
                  </div>
                  <div className="gallery-card-bar">
                    {m.loader !== "eff" && pinned.includes(`${group.name}/${m.name}`) && (
                      <span className="gallery-pin" title="已置顶">
                        📌
                      </span>
                    )}
                    <span className="gallery-card-name">{m.name}</span>
                    <label className="switch" onClick={(e) => e.stopPropagation()}>
                      <input type="checkbox" checked={m.enabled} onChange={() => handleRowToggle(m)} />
                      <span className="slider" />
                    </label>
                  </div>
                </div>
              ))}
            </div>

            {visibleMods.length === 0 && (
              <div className="empty-hint">
                {search ? `没有匹配「${search}」的 Mod` : "该角色下暂无 Mod"}
              </div>
            )}

            <div className="detail-drop-hint">
              <span className="drop-icon">📁</span>
              <span>点击右上角「导入 Mod」添加，或将压缩包 / Mod 文件夹拖入</span>
            </div>
          </div>
        )}
      </div>

      {/* 右栏：Mod 详情 */}
      <div className="detail-panel">
        {selected ? (
          <>
            <div
              className={`detail-preview ${dragOver ? "drag-over" : ""}`}
              title={selected.cover ? "双击在悬浮图片窗查看原图" : undefined}
              onDoubleClick={(e) => {
                if (!selected.cover) return;
                e.preventDefault();
                if (selectedIsEff) {
                  void invoke("eff_open_image", {
                    id: "endfield",
                    character: selected.character,
                    name: selected.folder_name,
                    cover: selected.cover,
                    title: selected.name,
                  }).catch((err) => setSaveMsg(`打开图片失败：${String(err)}`));
                  return;
                }
                void invoke("open_mod_image", {
                  character: group.name,
                  folderName: selected.folder_name,
                  cover: selected.cover,
                  title: selected.name,
                }).catch((err) => setSaveMsg(`打开图片失败：${String(err)}`));
              }}
              onDragOver={(e) => {
                e.preventDefault();
                setDragOver(true);
              }}
              onDragLeave={() => setDragOver(false)}
              onDrop={(e) => {
                e.preventDefault();
                setDragOver(false);
                const file = e.dataTransfer.files?.[0];
                if (file && file.type.startsWith("image/")) {
                  applyImage(file);
                } else {
                  setSaveMsg("请拖入图片文件（PNG / JPG）");
                }
              }}
            >
              {selected.cover ? (
                <Cover
                  key={`${selected.rel_path}-${coverBust}`}
                  basePath={selected.base_path || modsPath}
                  character={group.name}
                  cover={`${selected.folder_name}/${selected.cover}`}
                  bust={coverBust}
                />
              ) : (
                <span className="preview-placeholder">
                  {saving ? "保存中…" : selectedIsEff ? "拖入图片 / Ctrl+V 粘贴设置预览图（存为仓库内 _cover.png）" : "拖入图片 / Ctrl+V 粘贴设置预览图"}
                </span>
              )}
              <div className="preview-overlay">
                <span>{selected.cover ? "拖入图片 / Ctrl+V 粘贴替换 · 双击悬浮看原图" : "拖入图片 或 Ctrl+V 粘贴"}</span>
              </div>
            </div>

            {saveMsg && <div className="save-msg">{saveMsg}</div>}

            {/* 标题 + 重命名（QAQM 式） */}
            <div className="detail-title-row">
              {renamingMod ? (
                <input
                  className="detail-title-input"
                  autoFocus
                  value={renameModVal}
                  onChange={(e) => setRenameModVal(e.target.value)}
                  onBlur={handleRenameModCommit}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") handleRenameModCommit();
                    else if (e.key === "Escape") setRenamingMod(false);
                  }}
                  maxLength={120}
                />
              ) : (
                <>
                  <h3 className="detail-title">
                    <span className={`loader-tag ${selectedIsEff ? "eff" : "xxmi"}`}>
                      {selectedIsEff ? "EFF" : "XXMI"}
                    </span>
                    {selected.name}
                  </h3>
                  {!selectedIsEff && (
                    <button
                      className="rename-chip"
                      title="重命名 Mod"
                      onClick={() => {
                        setRenameModVal(selected.name);
                        setRenamingMod(true);
                      }}
                    >
                      ✏️ 重命名
                    </button>
                  )}
                </>
              )}
            </div>

            {selectedIsEff && (
              <div className="panel-box eff-info-box">
                <div className="panel-box-row">
                  <div className="panel-box-head">
                    <span className="panel-box-title">EFF Mod</span>
                    <span className="panel-box-hint">由 EFF 加载器（mod.ini）驱动</span>
                  </div>
                  <div className="eff-info-body">
                    <p>管理器通过「目录联接」控制启用：启用时在游戏 plugin\mods 中建立指向 EFF 仓库的联接，停用时移除联接。Mod 的切换热键、参数由作者在 mod.ini 中定义（游戏内 Ins 打开 EFF 面板）。</p>
                    {selected.conflict && <p role="alert">生效目录中存在同名冲突项，无法判断启用状态，请检查 plugin\mods。</p>}
                    {selected.suspect && <p role="alert">该文件夹内容看起来是 XXMI 格式的 Mod，EFF 无法识别 3DMigoto 结构。</p>}
                  </div>
                </div>
              </div>
            )}

{!selectedIsEff && (<>
            {/* 外观分区（下拉，含统计） */}
            <div className="panel-box">
              <div className="panel-box-row">
                <div className="panel-box-head">
                  <span className="panel-box-title">外观分区</span>
                  <span className="panel-box-hint">只调整整理位置，不改变启用状态</span>
                </div>
                <select
                  className="panel-select"
                  value={modSections[selected.rel_path] || "base"}
                  onChange={(e) => handleSetSection(selected, e.target.value)}
                >
                  <option value="base">
                    原角色 · {baseEnabled} 启用 / {baseMods.length} Mod
                  </option>
                  {officialSkins.map((skin) => {
                    const sm = group.mods.filter(
                      (m) => modSections[m.rel_path] === skin.sectionId
                    );
                    return (
                      <option key={skin.sectionId} value={skin.sectionId}>
                        {skin.nameZh} · {sm.filter((m) => m.enabled).length} 启用 / {sm.length} Mod
                      </option>
                    );
                  })}
                  {sections.map((s) => {
                    const sm = group.mods.filter((m) => modSections[m.rel_path] === s.id);
                    return (
                      <option key={s.id} value={s.id}>
                        {s.name} · {sm.filter((m) => m.enabled).length} 启用 / {sm.length} Mod
                      </option>
                    );
                  })}
                </select>
              </div>
            </div>

</>)}
{!selectedIsEff && (<>
            {/* 备注 */}
            <div className="panel-box note-box">
              <div className="panel-box-row">
                <div className="panel-box-head">
                  <span className="panel-box-title">📝 备注</span>
                  <button
                    className="panel-link-btn"
                    onClick={() => {
                      setNoteDraft(selNote);
                      setEditingNote(true);
                    }}
                  >
                    {selNote ? "编辑" : "添加"}
                  </button>
                </div>
                {editingNote ? (
                  <div className="note-editor">
                    <textarea
                      className="note-textarea"
                      autoFocus
                      placeholder="点击添加备注..."
                      value={noteDraft}
                      onChange={(e) => setNoteDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) saveNote();
                      }}
                    />
                    <div className="note-editor-actions">
                      <button className="panel-link-btn" onClick={saveNote}>
                        保存
                      </button>
                      <button
                        className="panel-link-btn dim"
                        onClick={() => setEditingNote(false)}
                      >
                        取消
                      </button>
                    </div>
                  </div>
                ) : (
                  <div
                    className={`note-text ${selNote ? "" : "note-empty"}`}
                    onClick={() => {
                      setNoteDraft(selNote);
                      setEditingNote(true);
                    }}
                  >
                    {selNote || "点击添加备注..."}
                  </div>
                )}
              </div>
            </div>

</>)}
            {/* 状态 */}
            <div className="detail-status">
              <span className={`status-dot ${selected.enabled ? "on" : "off"}`} />
              {selected.enabled ? "已启用" : "已停用"}
            </div>

{!selectedIsEff && (<>
            {/* 快捷键（解析 mod.ini [Key*] 段，可直接改键） */}
            <div className="panel-box hk-box">
              <div className="panel-box-row">
                <div className="panel-box-head">
                  <span className="panel-box-title">⌨ 快捷键</span>
                  <button
                    className="panel-icon-btn"
                    title="重新解析快捷键"
                    onClick={() => setCoverBust(Date.now())}
                  >
                    🔄
                  </button>
                </div>
                {hkEditing && (
                  <div className="hk-capture-bar">
                    {hkCaptured ? (
                      <span className="keycap preview">{hkCaptured}</span>
                    ) : (
                      <span className="hk-capture-hint">请按下新的按键组合…（Esc 取消 / Enter 确认）</span>
                    )}
                    <button
                      className="panel-link-btn"
                      onClick={saveHotkey}
                      disabled={!hkCaptured}
                    >
                      确认
                    </button>
                    <button
                      className="panel-link-btn dim"
                      onClick={() => {
                        setHkEditing(null);
                        setHkCaptured("");
                      }}
                    >
                      取消
                    </button>
                  </div>
                )}
                <div className="hk-list">
                  {hotkeys && hotkeys.length > 0 ? (
                    hotkeys.map((hk) => (
                      <div key={hk.section} className="hk-row">
                        <span className="hk-name" title={`[${hk.section}] ${hk.raw}`}>
                          {hk.description}
                        </span>
                        {hkEditing?.section === hk.section ? (
                          <span className="keycap editing">编辑中…</span>
                        ) : (
                          <span className="hk-right">
                            <span className="keycap">{hk.keys.join("+") || hk.raw}</span>
                            <button
                              className="hk-pen"
                              title="修改此快捷键"
                              onClick={() => {
                                setHkEditing({ section: hk.section, desc: hk.description });
                                setHkCaptured("");
                              }}
                            >
                              ✏️
                            </button>
                          </span>
                        )}
                      </div>
                    ))
                  ) : (
                    <div className="hk-empty">
                      {hotkeys ? "该 Mod 没有定义快捷键（无 [Key*] 段）" : "解析中…"}
                    </div>
                  )}
                </div>
              </div>
            </div>

</>)}
            {/* 操作按钮行（QAQM 式） */}
            <div className="panel-actions">
              {selectedIsEff ? (
                <>
                  <button
                    className="panel-btn"
                    onClick={() => {
                      void invoke("eff_open_folder", { id: "endfield", character: selected.character, name: selected.folder_name })
                        .then(() => setSaveMsg(""))
                        .catch((err) => setSaveMsg(`打开失败：${String(err)}`));
                    }}
                    title="在资源管理器中打开 EFF 仓库里的 Mod 文件夹"
                  >
                    📁 仓库文件夹
                  </button>
                  <button
                    className="panel-btn delete"
                    onClick={() => setDeleting(selected)}
                    title="删除此 Mod（移到回收站）"
                  >
                    🗑 删除
                  </button>
                </>
              ) : (
                <>
                  <button
                    className={selPinned ? "pin-btn active" : "pin-btn"}
                    onClick={handleTogglePin}
                    title={selPinned ? "取消置顶" : "置顶此 Mod（排序时优先显示）"}
                  >
                    {selPinned ? "📌 取消置顶" : "🔺 置顶"}
                  </button>
                  <button className="panel-btn" onClick={() => handleOpenFolder(selected)}>
                    📁 源文件
                  </button>
                  <button className="panel-btn repair" disabled title="功能开发中（待办 3）">
                    🛠 修复
                  </button>
                  <button
                    className="panel-btn delete"
                    onClick={() => setDeleting(selected)}
                    title="删除此 Mod（移到回收站）"
                  >
                    🗑 删除
                  </button>
                </>
              )}
            </div>
          </>
        ) : (
          <div className="detail-empty">选择左侧的 Mod 查看详情</div>
        )}
      </div>

      {/* 删除确认弹窗（二次确认） */}
      {moving && (
        <div className="modal-overlay" onClick={() => setMoving(null)}>
          <div className="confirm-modal" onClick={(e) => e.stopPropagation()}>
            <div className="confirm-icon">⇄</div>
            <h3 className="confirm-title">移动 Mod</h3>
            <p className="confirm-text">
              把 "<strong>{moving.name}</strong>" 从{" "}
              <strong>{moving.character}</strong> 移动到：
            </p>
            <div className="move-char-list">
              {moveTargets
                .filter((n) => n !== moving.character)
                .map((n) => (
                  <button
                    key={n}
                    className={`move-char-item ${moveTarget === n ? "active" : ""}`}
                    onClick={() => setMoveTarget(n)}
                  >
                    {n}
                  </button>
                ))}
            </div>
            <p className="confirm-warn">
              {moving.loader === "eff"
                ? "目标角色文件夹不存在时会自动创建；已启用的 Mod 会同步重建目录联接，移动后保持启用/禁用状态，备注与置顶记录同步更新。"
                : "移动后保持当前的启用/禁用状态，预设与更新检测记录会同步更新。"}
            </p>
            <div className="confirm-actions">
              <button
                className="confirm-primary"
                disabled={!moveTarget || moveBusy}
                onClick={handleMoveMod}
              >
                {moveBusy ? "移动中…" : "确认移动"}
              </button>
              <button className="confirm-cancel" onClick={() => setMoving(null)}>
                取消
              </button>
            </div>
          </div>
        </div>
      )}
      {deleting && (
        <div className="modal-overlay" onClick={() => setDeleting(null)}>
          <div className="confirm-modal" onClick={(e) => e.stopPropagation()}>
            <div className="confirm-icon">⚠️</div>
            <h3 className="confirm-title">确认删除</h3>
            <p className="confirm-text">
              确定要把模组 "<strong>{deleting.name}</strong>" 移入回收站吗？
              <br />
              之后可在系统回收站中恢复。
            </p>
            {deleting.enabled && (
              <p className="confirm-warn">此模组当前处于启用状态</p>
            )}
            {deleting.loader === "eff" && (
              <p className="hint">将从 EFF 仓库移入回收站；若已启用，会先移除生效目录中的目录联接。</p>
            )}
            <div className="confirm-actions">
              <button className="confirm-primary" onClick={handleConfirmDelete}>
                移入回收站
              </button>
              <button className="confirm-cancel" onClick={() => setDeleting(null)}>
                取消
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

// ===== 预设视图 =====
// ===== GameBanana 市场类型 =====
type MarketCategory = { id: number; name: string; item_count: number; icon_url: string; group: string };
type MarketTopSub = {
  id: number;
  name: string;
  url: string;
  image: string;
  author: string;
  likes: number;
  period: string;
};
type MarketComment = {
  id: number;
  author: string;
  avatar: string;
  text: string;
  date_added: number;
};
type MarketMod = {
  id: number;
  name: string;
  url: string;
  author: string;
  image: string;
  likes: number;
  views: number;
  date_added: number;
};
type MarketModList = { records: MarketMod[]; total: number; page: number; has_more: boolean };
type MarketFile = { id: number; filename: string; size: number; download_url: string };
type MarketModDetail = {
  id: number;
  name: string;
  url: string;
  author: string;
  text: string;
  images: string[];
  files: MarketFile[];
  likes: number;
  views: number;
  downloads: number;
  category: string;
};

const MARKET_SORTS: { value: string; label: string }[] = [
  { value: "", label: "默认排序" },
  { value: "Generic_MostLiked", label: "最多点赞" },
  { value: "Generic_MostDownloaded", label: "最多下载" },
  { value: "Generic_MostViewed", label: "最多浏览" },
];

/// 归一化名字：去空格/标点/括号，便于本地角色与 GameBanana 分类互相匹配
function normName(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9\u4e00-\u9fa5]/g, "");
}

/// GameBanana 分类英文名 ↔ 本地中文角色目录名（来源：终末地官网干员情报）
const GB_CN_NAME_MAP: [string, string][] = [
  ["Si", "祀"],
  ["Arcane", "诀"],
  ["Endministrator (F)", "女主"],
  ["Endministrator (M)", "男主"],
  ["Perlica", "佩丽卡"],
  ["Chen Qianyu", "陈千语"],
  ["Typhoeus", "提弗洛斯"],
  ["Purrchena", "噗切娜"],
  ["Liino", "梨诺"],
  ["Mi Fu", "弭弗"],
  ["Camille", "卡繆"],
  ["Zhuang Fangyi", "庄方宜"],
  ["Tangtang", "汤汤"],
  ["Rossi", "洛茜"],
  ["Laevatain", "莱万汀"],
  ["Yvonne", "伊冯"],
  ["Gilberta", "洁尔佩塔"],
  ["Ardelia", "艾尔黛拉"],
  ["Ember", "余烬"],
  ["Last Rite", "别礼"],
  ["Lifeng", "黎风"],
  ["Pogranichnik", "骏卫"],
  ["Alesh", "阿列什"],
  ["Arclight", "弧光"],
  ["Avywenna", "艾维文娜"],
  ["Da Pan", "大潘"],
  ["Snowshine", "昼雪"],
  ["Wulfgard", "狼卫"],
  ["Xaihi", "赛希"],
  ["Akekuri", "秋栗"],
  ["Antal", "安塔尔"],
  ["Catcher", "卡契尔"],
  ["Estella", "埃特拉"],
  ["Fluorite", "萤石"],
];

function gbNameToCn(gbName: string): string | undefined {
  const n = gbName.toLowerCase().trim();
  return GB_CN_NAME_MAP.find(([gb]) => gb.toLowerCase() === n)?.[1];
}
function cnToGbName(cn: string): string | undefined {
  return GB_CN_NAME_MAP.find(([, c]) => c === cn.trim())?.[0];
}

/// 两个名字是否匹配（归一化后相等或互为前缀）
function matchPair(a: string, b: string): boolean {
  const x = normName(a);
  const y = normName(b);
  if (!x || !y) return false;
  return x === y || x.startsWith(y) || y.startsWith(x);
}

/// 用本地角色名（映射表/拼音）匹配 GameBanana 分类
function matchCategory(
  cats: MarketCategory[],
  charName: string,
  groups: CharacterGroup[]
): MarketCategory | undefined {
  const gb = cnToGbName(charName);
  if (gb) {
    const hit = cats.find((c) => c.name.toLowerCase() === gb.toLowerCase());
    if (hit) return hit;
  }
  const g = groups.find((x) => x.name === charName);
  if (g) {
    const hit = cats.find(
      (c) => matchPair(c.name, g.name) || (g.pinyin && matchPair(c.name, g.pinyin))
    );
    if (hit) return hit;
  }
  return cats.find((c) => matchPair(c.name, charName));
}

/// 用 GameBanana 分类名匹配本地角色目录名（映射表 → 拼音 → 名称前缀）
function matchLocalGroup(
  groups: CharacterGroup[],
  gbName: string
): CharacterGroup | undefined {
  const cn = gbNameToCn(gbName);
  if (cn) {
    const g = groups.find((x) => x.name === cn);
    if (g) return g;
  }
  return groups.find(
    (g) => matchPair(gbName, g.name) || (g.pinyin && matchPair(gbName, g.pinyin))
  );
}

/// 粗略清洗 GameBanana 的描述 HTML（去脚本/样式/内联事件）
function sanitizeGbHtml(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/gi, "")
    .replace(/<iframe[\s\S]*?<\/iframe>/gi, "")
    .replace(/<style[\s\S]*?<\/style>/gi, "")
    .replace(/\son\w+\s*=\s*"[^"]*"/gi, "")
    .replace(/\son\w+\s*=\s*'[^']*'/gi, "");
}

function fmtCompact(n: number): string {
  if (n >= 1_000_000) return (n / 1_000_000).toFixed(1).replace(/\.0$/, "") + "M";
  if (n >= 1_000) return (n / 1_000).toFixed(1).replace(/\.0$/, "") + "k";
  return String(n);
}

function fmtSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + " MB";
  if (bytes >= 1024) return (bytes / 1024).toFixed(0) + " KB";
  return bytes + " B";
}

// ===== 全局下载中心（右下角浮窗，不持久化，退出程序即消失） =====
function DlCenter({
  tasks,
  minimized,
  onToggle,
  onCancel,
  onRemove,
}: {
  tasks: DlTask[];
  minimized: boolean;
  onToggle: () => void;
  onCancel: (taskId: string) => void;
  onRemove: (taskId: string) => void;
}) {
  if (minimized) {
    return (
      <button
        className="dl-fab"
        onClick={onToggle}
        title={`下载列表（${tasks.length} 个任务）`}
      >
        ⬇
        {tasks.length > 0 && <span className="dl-fab-badge">{tasks.length}</span>}
      </button>
    );
  }
  return (
    <div className="dl-center">
      <div className="dl-center-head">
        <span>⬇ 下载列表</span>
        <button className="dl-center-min" onClick={onToggle} title="最小化">
          —
        </button>
      </div>
      <div className="dl-center-body">
        {tasks.length === 0 ? (
          <div className="dl-center-empty">暂无下载任务</div>
        ) : (
          tasks.map((t) => {
            if (t.status !== "active") {
              // 终态：完成/失败/取消，保留显示，✕ = 从列表移除
              const done = t.status === "done";
              return (
                <div key={t.id} className={`dl-task ${done ? "dl-task-done" : "dl-task-failed"}`}>
                  <div className="dl-task-name" title={t.modUrl ? `打开 GameBanana 页面：${t.filename}` : t.filename}>
                    {t.modUrl ? (
                      <span className="dl-task-link" onClick={() => openUrl(t.modUrl!)}>
                        {done ? "✓ " : t.status === "failed" ? "✗ " : ""}
                        {t.filename}
                      </span>
                    ) : (
                      <>
                        {done ? "✓ " : t.status === "failed" ? "✗ " : ""}
                        {t.filename}
                      </>
                    )}
                  </div>
                  <div className="dl-task-row">
                    {done && t.targetPath ? (
                      <span
                        className={`dl-task-info ok dl-task-open`}
                        title={`打开所在目录：${t.targetPath}`}
                        onClick={() => revealItemInDir(t.targetPath!)}
                      >
                        已完成 · {t.note}
                      </span>
                    ) : (
                      <span className={`dl-task-info ${done ? "ok" : "bad"}`}>
                        {done ? "已完成" : t.status === "failed" ? "下载失败" : "已取消"}
                        {t.note ? ` · ${t.note}` : ""}
                      </span>
                    )}
                    <button
                      className="dl-task-cancel"
                      title="从列表移除"
                      onClick={() => onRemove(t.id)}
                    >
                      ✕
                    </button>
                  </div>
                </div>
              );
            }
            // 进行中：进度条 + 取消
            const pct = t.total ? Math.min(100, (t.downloaded / t.total) * 100) : null;
            return (
              <div key={t.id} className="dl-task">
                <div className="dl-task-name" title={t.modUrl ? `打开 GameBanana 页面：${t.filename}` : t.filename}>
                  {t.modUrl ? (
                    <span className="dl-task-link" onClick={() => openUrl(t.modUrl!)}>
                      {t.filename}
                    </span>
                  ) : (
                    t.filename
                  )}
                </div>
                <div className="dl-task-bar">
                  <div
                    className="dl-task-bar-fill"
                    style={{ width: pct !== null ? `${pct}%` : "40%" }}
                  />
                </div>
                <div className="dl-task-row">
                  <span className="dl-task-info">
                    {pct !== null
                      ? `${Math.round(pct)}% · ${fmtSize(t.downloaded)} / ${fmtSize(t.total ?? 0)}`
                      : `${fmtSize(t.downloaded)}`}
                  </span>
                  <button className="dl-task-cancel" title="取消下载" onClick={() => onCancel(t.id)}>
                    ✕
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}

// ===== Mod 市场（GameBanana 在线检索，复刻 IMM 在线模式） =====
/** 游戏 id -> 显示名（市场副标题用） */
const GAME_NAMES: Record<string, string> = {
  endfield: "明日方舟：终末地",
  starrail: "崩坏：星穹铁道",
  wuthering: "鸣潮",
  zenless: "绝区零",
  neverness: "异环",
};
/** 全局下载中心的一个下载任务（终态保留在列表里，退出程序即清空） */
type DlTaskStatus = "active" | "done" | "failed" | "cancelled";
type DlTask = {
  id: string;
  filename: string;
  downloaded: number;
  total: number | null;
  status: DlTaskStatus;
  /** 终态说明：已完成（安装/保存路径）、失败原因等 */
  note?: string;
  /** GameBanana 页面链接（任务名可点击跳转） */
  modUrl?: string;
  /** 完成后的目标路径（安装目录 / 下载的文件，绿色字可点击在资源管理器打开） */
  targetPath?: string;
};
function MarketView({
  gameId,
  isPak,
  groups,
  modsPath,
  pakActive,
  pakDisabled,
  pakPathError,
  initialChar,
  heroScale,
  cardSize,
  onInstalled,
  setMsg,
  setError,
  dlTasks,
  onTaskEnd,
  onCancelTask,
  onRegisterUrl,
}: {
  /** 当前激活游戏 id（市场随游戏切换；key 绑定此值使切换时重建） */
  gameId: string;
  /** 当前游戏是否为 PAK 类型（决定使用 PAK 安装流程） */
  isPak: boolean;
  groups: CharacterGroup[];
  modsPath: string;
  pakActive: string;
  pakDisabled: string;
  pakPathError: string;
  initialChar: string;
  /** 中央推荐大卡片的显示大小（占容器宽度百分比，等比缩放） */
  heroScale: number;
  /** 小卡片宽度 px（系统设置可调） */
  cardSize: number;
  onInstalled: (installedGameId: string) => void;
  setMsg: (s: string) => void;
  setError: (s: string) => void;
  /** 进行中的下载任务（全局下载中心数据源） */
  dlTasks: DlTask[];
  /** 任务结束（成功/失败/取消）：转为终态保留在列表；targetPath 供「打开所在目录」 */
  onTaskEnd: (
    taskId: string,
    status: "done" | "failed" | "cancelled",
    note?: string,
    targetPath?: string,
  ) => void;
  /** 取消下载任务 */
  onCancelTask: (taskId: string) => void;
  /** 触发下载时登记 GameBanana 页面链接 */
  onRegisterUrl: (taskId: string, modUrl: string) => void;
}) {
  const [categories, setCategories] = useState<MarketCategory[]>([]);
  const [catId, setCatId] = useState(0); // 0 = 最新发布（首页订阅流）
  const [sort, setSort] = useState("");
  const [page, setPage] = useState(1);
  const [termInput, setTermInput] = useState("");
  const [term, setTerm] = useState(""); // 回车提交后生效
  const [list, setList] = useState<MarketModList | null>(null);
  const [loading, setLoading] = useState(false);
  const [detail, setDetail] = useState<MarketModDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [shot, setShot] = useState(0); // 详情面板当前截图下标
  // 下载按钮的二级菜单（当前展开的文件 id；null = 关闭）
  const [dlMenu, setDlMenu] = useState<number | null>(null);
  const [pakInstall, setPakInstall] = useState<{ file: MarketFile; detail: MarketModDetail; character: string } | null>(null);
  // IMM 复刻：首页 TopSubs 轮播
  const [topSubs, setTopSubs] = useState<MarketTopSub[]>([]);
  const [topSubIndex, setTopSubIndex] = useState(0);
  // 手动翻页计数：变化时重置自动播放计时，避免刚点完立刻被自动翻走
  const [subNavKey, setSubNavKey] = useState(0);
  // IMM 复刻：详情评论区
  const [comments, setComments] = useState<MarketComment[]>([]);
  const [commentsLoading, setCommentsLoading] = useState(false);
  // 刷新令牌：递增时重新拉取分类 / 轮播 / 列表
  const [refreshKey, setRefreshKey] = useState(0);
  // 初始角色匹配只在首次加载做，避免刷新时覆盖用户手动选的分类
  const initialMatchedRef = useRef(false);

  // 加载分类（随刷新更新）；初始角色匹配只做一次
  useEffect(() => {
    invoke<MarketCategory[]>("market_categories")
      .then((cats) => {
        setCategories(cats);
        if (initialChar && !initialMatchedRef.current) {
          initialMatchedRef.current = true;
          const m = matchCategory(cats, initialChar, groups);
          if (m) setCatId(m.id);
        }
      })
      .catch((e) => setError(String(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshKey]);

  // 首页轮播推荐（随刷新更新）
  useEffect(() => {
    invoke<MarketTopSub[]>("market_top_subs")
      .then((subs) => setTopSubs(subs.slice(0, 12)))
      .catch(() => setTopSubs([])); // 轮播失败不影响主列表
  }, [refreshKey]);

  // 轮播自动播放（5 秒，与 IMM 一致；手动翻页后重新计时）
  useEffect(() => {
    if (topSubs.length <= 1) return;
    const t = window.setInterval(() => {
      setTopSubIndex((i) => (i + 1) % topSubs.length);
    }, 5000);
    return () => window.clearInterval(t);
  }, [topSubs.length, subNavKey]);

  // 左右翻页（循环）
  const goSub = (delta: number) => {
    if (topSubs.length <= 1) return;
    setTopSubIndex((i) => (i + delta + topSubs.length) % topSubs.length);
    setSubNavKey((k) => k + 1);
  };

  // ===== 拖拽轮播 =====
  const dragRef = useRef<{ x: number; y: number; active: boolean; lastDx: number } | null>(null);
  const dragMovedRef = useRef(false);
  const [dragX, setDragX] = useState(0);

  const onSlidePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (topSubs.length <= 1) return;
    if (e.pointerType === "mouse" && e.button !== 0) return;
    dragMovedRef.current = false;
    dragRef.current = { x: e.clientX, y: e.clientY, active: false, lastDx: 0 };
  };

  const onSlidePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    if (!d.active) {
      if (Math.abs(dx) < 6) return;
      // 纵向手势不拦截，交还给列表滚动
      if (Math.abs(dy) > Math.abs(dx)) {
        dragRef.current = null;
        return;
      }
      d.active = true;
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    // 阻尼：拖得越远增益越小，上限 140px
    const damped = Math.sign(dx) * Math.min(140, Math.abs(dx) * 0.6);
    d.lastDx = damped;
    dragMovedRef.current = true;
    setDragX(damped);
  };

  const endSlideDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    dragRef.current = null;
    if (!d) return;
    if (d.active) {
      try {
        e.currentTarget.releasePointerCapture(e.pointerId);
      } catch {
        /* 指针捕获已自动释放 */
      }
      // 拖动超过 60px 视为翻页
      if (Math.abs(d.lastDx) >= 60) goSub(d.lastDx < 0 ? 1 : -1);
    }
    setDragX(0);
  };

  const onSlideClick = () => {
    if (dragMovedRef.current) {
      dragMovedRef.current = false;
      return; // 刚拖过，不当作点击
    }
    if (topSubs[topSubIndex]) openDetail(topSubs[topSubIndex].id);
  };

  // 拉取列表
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    (async () => {
      try {
        const r = term
          ? await invoke<MarketModList>("market_search", { term, page })
          : await invoke<MarketModList>("market_mods", { categoryId: catId, sort, page });
        if (!cancelled) setList(r);
      } catch (e) {
        if (!cancelled) {
          setList({ records: [], total: 0, page: 1, has_more: false });
          setError(String(e));
        }
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [catId, sort, page, term, refreshKey]);

  const detailRef = useRef<MarketModDetail | null>(null);
  detailRef.current = detail;

  // 选分类 / 排序时回到第 1 页
  function handleCatChange(id: number) {
    setCatId(id);
    setPage(1);
    setTerm("");
    setTermInput("");
  }
  function handleSortChange(s: string) {
    setSort(s);
    setPage(1);
  }
  function handleSearchSubmit() {
    const t = termInput.trim();
    if (t) {
      setTerm(t);
      setCatId(0); // 搜索覆盖分类过滤
    } else {
      setTerm("");
    }
    setPage(1);
  }

  // 刷新：重新拉取分类、轮播和当前列表（保持当前分类/搜索/排序/页码）
  function handleRefresh() {
    setRefreshKey((k) => k + 1);
  }

  async function openDetail(id: number) {
    setDetailLoading(true);
    setShot(0);
    setComments([]);
    try {
      const d = await invoke<MarketModDetail>("market_mod_detail", { modId: id });
      setDetail(d);
      // 评论按需加载，失败不影响详情展示
      setCommentsLoading(true);
      invoke<MarketComment[]>("market_comments", { modId: id })
        .then(setComments)
        .catch(() => setComments([]))
        .finally(() => setCommentsLoading(false));
    } catch (e) {
      setError(String(e));
    } finally {
      setDetailLoading(false);
    }
  }

  /// 安装目标角色目录：优先匹配本地角色名，否则用分类名
  function targetCharacter(d: MarketModDetail): string {
    const gbCat = categories.find((c) => c.id === catId)?.name || d.category;
    const local = matchLocalGroup(groups, gbCat);
    return local ? local.name : gbCat;
  }

  async function preparePakInstall(f: MarketFile, d: MarketModDetail) {
    if (!/\.(zip|7z|rar|pak)$/i.test(f.filename)) {
      setError("PAK 市场安装支持 ZIP、7z、RAR 压缩包或 .pak 文件");
      return;
    }
    let character = "";
    try { character = await invoke<string>("pak_guess_character", { stem: `${d.name} ${f.filename}` }); } catch { /* 可手动选择 */ }
    setPakInstall({ file: f, detail: d, character });
  }

  async function handleDownload(f: MarketFile, d: MarketModDetail, pakTarget?: { character: string; name: string }) {
    const char = pakTarget?.character || targetCharacter(d);
    const taskId = String(f.id);
    onRegisterUrl(taskId, d.url);
    try {
      const installed = await invoke<string>("market_download", {
        modsPath: pakTarget ? pakActive : modsPath,
        pakDisabled: pakTarget ? pakDisabled : null,
        downloadUrl: f.download_url,
        filename: f.filename,
        character: char,
        modName: pakTarget?.name || d.name,
        // 安装时把下载页预览图一并存为 mod 封面
        coverUrl: d.images[0] || "",
        taskId,
        // 记录安装来源（更新检测用）
        gbModId: d.id,
        pageUrl: d.url,
        gameId,
      });
      setMsg(`已安装到 ${installed}`);
      onInstalled(gameId);
      onTaskEnd(
        taskId,
        "done",
        `已安装到 ${installed}`,
        `${pakTarget ? pakDisabled : modsPath}/${installed}`,
      );
    } catch (e) {
      const msg = String(e);
      if (msg.includes("已取消")) {
        setMsg("已取消下载");
        onTaskEnd(taskId, "cancelled");
      } else {
        setError(msg);
        onTaskEnd(taskId, "failed", msg);
      }
    }
  }

  /// 仅下载：保存到用户设置的下载文件夹（默认系统下载文件夹），不安装
  async function handleSaveDownload(f: MarketFile, d: MarketModDetail) {
    const taskId = `save-${f.id}`;
    onRegisterUrl(taskId, d.url);
    try {
      const dir = await invoke<string>("get_download_dir");
      const path = await invoke<string>("market_download_file", {
        downloadUrl: f.download_url,
        filename: f.filename,
        saveDir: dir,
        taskId,
      });
      setMsg(`已下载到 ${path}`);
      onTaskEnd(taskId, "done", `已保存到 ${path}`, path);
    } catch (e) {
      const msg = String(e);
      if (msg.includes("已取消")) {
        setMsg("已取消下载");
        onTaskEnd(taskId, "cancelled");
      } else {
        setError(msg);
        onTaskEnd(taskId, "failed", msg);
      }
    }
  }

  const activeCat = categories.find((c) => c.id === catId);
  const perPage = term ? 60 : 50;
  const totalPages = list ? Math.max(1, Math.ceil(list.total / perPage)) : 1;

  return (
    <div className="market-view">
      {/* 顶栏：标题 + 分类选择 + 搜索 + 排序 */}
      <div className="market-header panel-box">
        <div className="char-header-top">
          <h2>🛒 Mod 市场</h2>
          <span className="char-subtitle">
            来自 GameBanana 的 {GAME_NAMES[gameId] || gameId} Mod 在线检索
            {isPak && "（支持 ZIP / 7z / RAR 压缩包与 .pak 文件）"}
          </span>
          <div className="char-header-actions">
            <button
              className="panel-btn"
              onClick={handleRefresh}
              disabled={loading}
              title="重新拉取分类、推荐和当前列表"
            >
              <span
                className={loading ? "market-refresh-icon spinning" : "market-refresh-icon"}
              >
                🔄
              </span>
              {loading ? "刷新中…" : "刷新"}
            </button>
          </div>
        </div>
        <div className="char-toolbar market-toolbar">
          <select
            className="market-cat-select"
            value={catId}
            onChange={(e) => handleCatChange(Number(e.target.value))}
            title="选择角色分类"
          >
            <option value={0}>🔥 最新发布（全部分类）</option>
            {categories.filter((c) => c.group !== "general").map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}（{c.item_count}）
              </option>
            ))}
            {categories.some((c) => c.group === "general") && (
              <optgroup label="武器 / 其他">
                {categories.filter((c) => c.group === "general").map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}（{c.item_count}）
                  </option>
                ))}
              </optgroup>
            )}
          </select>
          <div className="market-search-box">
            <input
              value={termInput}
              placeholder="搜索 GameBanana Mod 名称..."
              onChange={(e) => setTermInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleSearchSubmit();
              }}
            />
            <button
              className="market-search-btn"
              onClick={handleSearchSubmit}
              title="搜索"
            >
              🔍
            </button>
            {term && (
              <button
                className="market-search-clear"
                title="清除搜索"
                onClick={() => {
                  setTerm("");
                  setTermInput("");
                  setPage(1);
                }}
              >
                ✕
              </button>
            )}
          </div>
          <select
            className="market-sort-select"
            value={sort}
            onChange={(e) => handleSortChange(e.target.value)}
            title="排序方式"
          >
            {MARKET_SORTS.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </select>
        </div>
        <div className="market-status">
          {term ? (
            <span>
              搜索「{term}」共 {list?.total ?? 0} 个结果
            </span>
          ) : (
            <span>
              {catId === 0
                ? "最新发布的 Mod"
                : `${activeCat?.name ?? ""} 分类共 ${list?.total ?? 0} 个 Mod`}
            </span>
          )}
        </div>
      </div>

      {/* Mod 卡片网格 */}
      <div className="market-body">
        {/* IMM 复刻：首页 TopSubs 轮播推荐 */}
        {catId === 0 && !term && topSubs.length > 0 && (
          <div
            className="market-carousel"
            style={{ "--market-hero-w": `${heroScale}%` } as React.CSSProperties}
          >
            <div
              className={`market-carousel-slide${dragX !== 0 ? " dragging" : ""}`}
              style={{
                backgroundImage: topSubs[topSubIndex]?.image ? `url(${topSubs[topSubIndex].image})` : undefined,
                transform: dragX ? `translateX(${dragX}px)` : undefined,
              }}
              onClick={onSlideClick}
              onPointerDown={onSlidePointerDown}
              onPointerMove={onSlidePointerMove}
              onPointerUp={endSlideDrag}
              onPointerCancel={endSlideDrag}
              onDragStart={(e) => e.preventDefault()}
              title={topSubs[topSubIndex]?.name}
            >
              <div className="market-carousel-caption">
                <span className="market-carousel-title">{topSubs[topSubIndex]?.name}</span>
                <span className="market-carousel-author">by {topSubs[topSubIndex]?.author || "?"}</span>
              </div>
            </div>
            {topSubs.length > 1 && (
              <>
                <button
                  className="market-carousel-nav prev"
                  title="上一个"
                  aria-label="上一个"
                  onClick={() => goSub(-1)}
                >
                  <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                    <path d="M15 18l-6-6 6-6" />
                  </svg>
                </button>
                <button
                  className="market-carousel-nav next"
                  title="下一个"
                  aria-label="下一个"
                  onClick={() => goSub(1)}
                >
                  <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                    <path d="M9 18l6-6-6-6" />
                  </svg>
                </button>
              </>
            )}
            {topSubs.length > 1 && (
              <div className="market-carousel-dots">
                {topSubs.map((_, i) => (
                  <button
                    key={i}
                    className={i === topSubIndex ? "active" : ""}
                    title={`第 ${i + 1} 张`}
                    onClick={() => {
                      setTopSubIndex(i);
                      setSubNavKey((k) => k + 1);
                    }}
                  />
                ))}
              </div>
            )}
          </div>
        )}
        {loading ? (
          <div className="market-loading">加载中...</div>
        ) : !list || list.records.length === 0 ? (
          <div className="market-empty">
            <div className="market-empty-icon">🕸️</div>
            <div>没有找到 Mod</div>
            <div className="hint">换个分类或搜索词试试</div>
          </div>
        ) : (
          <div className="market-grid" style={{ "--market-card-w": `${cardSize}px` } as React.CSSProperties}>
            {list.records.map((m) => (
              <div key={m.id} className="market-card" onClick={() => openDetail(m.id)}>
                <div className="market-card-cover">
                  {m.image ? (
                    <img src={m.image} loading="lazy" alt={m.name} />
                  ) : (
                    <div className="market-card-noimg">🧩</div>
                  )}
                </div>
                <div className="market-card-info">
                  <div className="market-card-name" title={m.name}>
                    {m.name}
                  </div>
                  <div className="market-card-meta">
                    <span className="market-card-author" title={m.author}>
                      {m.author || "?"}
                    </span>
                    <span className="market-card-stats">
                      <span title="点赞">👍 {fmtCompact(m.likes)}</span>
                      <span title="浏览">👁 {fmtCompact(m.views)}</span>
                    </span>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}

        {/* 分页 */}
        {!loading && list && list.records.length > 0 && (
          <div className="market-pager">
            <button
              disabled={page <= 1}
              onClick={() => setPage((p) => Math.max(1, p - 1))}
            >
              ← 上一页
            </button>
            <span>
              {catId === 0 && !term
                ? `第 ${page} 页`
                : `第 ${page} / ${Math.max(totalPages, page)} 页`}
            </span>
            <button
              disabled={catId === 0 && !term ? !list.has_more : !list.has_more && page >= totalPages}
              onClick={() => setPage((p) => p + 1)}
            >
              下一页 →
            </button>
          </div>
        )}
      </div>

      {/* 详情浮层 */}
      {detailLoading && <div className="market-detail-loading">加载详情中...</div>}
      {detail && (
        <div
          className="market-detail-mask"
          onClick={() => {
            setDetail(null);
            setDlMenu(null);
          }}
        >
          <div className="market-detail" onClick={(e) => e.stopPropagation()}>
            <button className="market-detail-close" onClick={() => { setDetail(null); setDlMenu(null); }} title="关闭">
              ✕
            </button>
            <div className="market-detail-head">
              <h3>{detail.name}</h3>
              {detail.url && (
                <button
                  className="market-detail-link"
                  onClick={() => openUrl(detail.url)}
                  title={`在浏览器打开 GameBanana 页面`}
                >
                  🔗 GameBanana 页面
                </button>
              )}
              <div className="market-detail-meta">
                <span>👤 {detail.author}</span>
                <span>👍 {fmtCompact(detail.likes)}</span>
                <span>👁 {fmtCompact(detail.views)}</span>
                <span>⬇ {fmtCompact(detail.downloads)}</span>
                {detail.category && (
                  <span className="market-detail-cat">{detail.category}</span>
                )}
              </div>
            </div>
            {detail.images.length > 0 && (
              <div className="market-detail-shots">
                <img src={detail.images[shot]} alt={detail.name} />
                {detail.images.length > 1 && (
                  <div className="market-detail-thumbs">
                    {detail.images.map((img, i) => (
                      <img
                        key={i}
                        src={img}
                        className={i === shot ? "active" : ""}
                        onClick={() => setShot(i)}
                        alt=""
                      />
                    ))}
                  </div>
                )}
              </div>
            )}
            <div className="market-detail-files">
              {detail.files.map((f) => {
                const p = dlTasks.find((x) => x.id === String(f.id));
                const pct = p && p.total ? Math.min(100, (p.downloaded / p.total) * 100) : null;
                return (
                  <div key={f.id} className="market-file-row">
                    <span className="market-file-name" title={f.filename}>
                      📦 {f.filename}
                    </span>
                    <span className="market-file-size">{fmtSize(f.size)}</span>
                    {p ? (
                      <div className="market-dl-progress">
                        <div
                          className="market-dl-bar"
                          style={{ width: pct !== null ? `${pct}%` : "40%" }}
                        />
                        <span className="market-dl-text">
                          {pct !== null
                            ? `${Math.round(pct)}%`
                            : `${fmtSize(p.downloaded)}`}
                        </span>
                        <button
                          className="market-dl-cancel"
                          title="取消下载"
                          onClick={() => onCancelTask(String(f.id))}
                        >
                          ✕
                        </button>
                      </div>
                    ) : (
                      <div className="market-dl-wrap">
                        <button
                          className="market-dl-btn"
                          onClick={() => setDlMenu(dlMenu === f.id ? null : f.id)}
                          title="选择下载方式"
                        >
                          ⬇ 下载 ▾
                        </button>
                        {dlMenu === f.id && (
                          <div className="market-dl-menu">
                            <button
                              className="market-dl-menu-item"
                              disabled={isPak ? !pakActive || !pakDisabled || !!pakPathError : !modsPath}
                              title={isPak ? "选择角色后下载安装 PAK Mod" : modsPath ? "下载并安装到对应角色目录" : "尚未配置 Mods 目录"}
                              onClick={() => {
                                setDlMenu(null);
                                if (isPak) void preparePakInstall(f, detail);
                                else void handleDownload(f, detail);
                              }}
                            >
                              📦 下载并安装
                            </button>
                            <button
                              className="market-dl-menu-item"
                              title="保存到下载文件夹（系统设置里可更改）"
                              onClick={() => {
                                setDlMenu(null);
                                handleSaveDownload(f, detail);
                              }}
                            >
                              💾 仅下载
                            </button>
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
              {detail.files.length === 0 && <span className="hint">该 Mod 没有可下载的文件</span>}
            </div>
            <div
              className="market-detail-desc"
              dangerouslySetInnerHTML={{ __html: sanitizeGbHtml(detail.text) }}
            />
            {/* IMM 复刻：评论区 */}
            <div className="market-comments">
              <div className="market-comments-title">💬 评论 {comments.length > 0 && `(${comments.length})`}</div>
              {commentsLoading ? (
                <div className="hint">评论加载中...</div>
              ) : comments.length > 0 ? (
                comments.map((c) => (
                  <div key={c.id} className="market-comment">
                    {c.avatar && (
                      <img className="market-comment-avatar" src={c.avatar} alt="" loading="lazy" />
                    )}
                    <div className="market-comment-body">
                      <div className="market-comment-meta">
                        <span className="market-comment-author">{c.author || "匿名"}</span>
                        <span className="market-comment-date">
                          {new Date(c.date_added * 1000).toLocaleDateString()}
                        </span>
                      </div>
                      <div
                        className="market-comment-text"
                        dangerouslySetInnerHTML={{ __html: sanitizeGbHtml(c.text) }}
                      />
                    </div>
                  </div>
                ))
              ) : (
                <div className="hint">暂无评论</div>
              )}
            </div>
          </div>
        </div>
      )}
      {pakInstall && <ImportDialog
        items={[{ path: pakInstall.file.filename, name: pakInstall.detail.name.replace(/[\\/:*?"<>|]/g, "_").replace(/[. ]+$/, "") || "Mod", character: pakInstall.character, size: 0 }]}
        characters={Array.from(new Set([...(BUILTIN_COVERS[gameId] || []), ...groups.map((g) => g.name)]))}
        busy={false}
        pakMode
        onCancel={() => setPakInstall(null)}
        onConfirm={(items) => {
          const item = items[0];
          if (!item) return;
          const { file, detail } = pakInstall;
          setPakInstall(null);
          void handleDownload(file, detail, { character: item.character, name: item.name });
        }}
      />}
    </div>
  );
}

function PresetsView({
  presets,
  presetName,
  setPresetName,
  onSave,
  onApply,
  onDelete,
}: {
  presets: Preset[];
  presetName: string;
  setPresetName: (v: string) => void;
  onSave: () => void;
  onApply: (name: string) => void;
  onDelete: (name: string) => void;
}) {
  return (
    <div className="view">
      <div className="view-header">
        <div>
          <h2>预设配置</h2>
          <div className="subtitle">
            保存当前启用的 Mod 组合，一键切换。预设不包含 Mod 部件的切换状态。
          </div>
        </div>
      </div>
      <div className="preset-form">
        <input value={presetName} onChange={(e) => setPresetName(e.target.value)} placeholder="预设名称（如：日常、战斗、清凉）" />
        <button className="primary" onClick={onSave}>💾 保存当前方案</button>
      </div>
      <div className="preset-list">
        {presets.map((p) => (
          <div key={p.name} className="preset-card">
            <div className="preset-info" onClick={() => onApply(p.name)}>
              <div className="preset-title">{p.name}</div>
              <div className="preset-sub">{p.enabled_mods.length} 个 Mod · {p.created_at}</div>
            </div>
            <div className="preset-actions">
              <button className="primary" onClick={() => onApply(p.name)}>应用</button>
              <button className="danger" onClick={() => onDelete(p.name)}>删除</button>
            </div>
          </div>
        ))}
        {presets.length === 0 && <div className="empty-hint">暂无预设，保存后可一键切换 Mod 方案</div>}
      </div>
    </div>
  );
}

type PakPreset = { name: string; created_at: string; entries: { character: string; name: string; enabled: boolean }[] };
type PakPresetResult = { moved: number; missing: string[]; error: string | null };

function PakPresetsView({ gameId, active, disabled, pathError, onError }: { gameId: string; active: string; disabled: string; pathError: string; onError: (message: string) => void }) {
  const [items, setItems] = useState<PakPreset[]>([]);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const load = async () => setItems(await invoke<PakPreset[]>("pak_list_presets", { gameId }));
  useEffect(() => { void load().catch((e) => onError(String(e))); }, [gameId]);
  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    try { await action(); } catch (e) { onError(String(e)); } finally { setBusy(false); }
  }
  function checkPaths() {
    if (!active || !disabled || pathError) throw new Error(pathError || "请先在系统设置中配置 Mod 生效目录和 Mod 仓库");
  }
  return <div className="view">
    <div className="view-header"><div><h2>预设配置</h2><div className="subtitle">保存仓库中 Mod 的启用状态；应用时只调整预设中记录的 Mod。</div></div></div>
    <div className="preset-form"><input value={name} onChange={(e) => setName(e.target.value)} placeholder="预设名称" />
      <button className="primary" disabled={busy} onClick={() => void run(async () => {
        checkPaths(); if (!name.trim()) throw new Error("请输入预设名称");
        await invoke("pak_save_preset", { gameId, repo: disabled, active, name: name.trim() }); setName(""); await load();
      })}>保存当前方案</button></div>
    <div className="preset-list">{items.map((p) => <div key={p.name} className="preset-card">
      <div className="preset-info"><div className="preset-title">{p.name}</div><div className="preset-sub">启用 {p.entries.filter((e) => e.enabled).length} 个 · 停用 {p.entries.filter((e) => !e.enabled).length} 个 · {p.created_at}</div></div>
      <div className="preset-actions"><button className="primary" disabled={busy} onClick={() => void run(async () => {
        checkPaths();
        const check = await invoke<{ missing: string[]; conflicts: string[] }>("pak_check_preset", { gameId, repo: disabled, active, name: p.name });
        if (check.missing.length) window.alert(`以下 Mod 已缺失，应用时将跳过：\n${check.missing.join("\n")}`);
        if (check.conflicts.length && !window.confirm(`以下 Mod 的映射存在冲突：\n${check.conflicts.join("\n")}\n\n继续应用将跳过这些冲突项，不覆盖或删除文件。是否继续？`)) return;
        const result = await invoke<PakPresetResult>("pak_apply_preset", { gameId, repo: disabled, active, name: p.name, skipConflicts: check.conflicts });
        const newlyMissing = result.missing.filter((item) => !check.missing.includes(item));
        const missing = newlyMissing.length ? `\n应用期间新发现缺失，已跳过：\n${newlyMissing.join("\n")}` : "";
        if (result.error) onError(`应用已停止：${result.error}\n已移动 ${result.moved} 个 Mod，之前的移动不会自动回滚。${missing}`);
        else if (missing) window.alert(`预设已应用，已移动 ${result.moved} 个 Mod。${missing}`);
      })}>应用</button><button className="danger" disabled={busy} onClick={() => void run(async () => {
        if (!window.confirm(`确定删除预设“${p.name}”？不会删除 Mod 文件。`)) return;
        await invoke("pak_delete_preset", { gameId, name: p.name }); await load();
      })}>删除</button></div></div>)}
      {items.length === 0 && <div className="empty-hint">暂无预设，保存后可恢复当前 Mod 目录状态</div>}</div>
  </div>;
}

// ===== 切换游戏视图 =====
function GamesView({
  games,
  activeGameId,
  onSwitch,
  onAddGame,
  onPakGameAdded,
  onRemoveGame,
  onRefreshGames,
}: {
  games: Game[];
  activeGameId: string;
  onSwitch: (id: string) => void;
  onAddGame: () => void;
  /** 添加 PAK 游戏成功后：切到新游戏并前往系统设置选择生效目录 */
  onPakGameAdded: (gameId: string) => void;
  onRemoveGame: (id: string) => void;
  onRefreshGames: () => void;
}) {
  const [builtins, setBuiltins] = useState<BuiltinGameInfo[]>([]);
  const [editingId, setEditingId] = useState("");
  const [editValue, setEditValue] = useState("");
  const [covers, setCovers] = useState<Record<string, string>>({});
  const [bust, setBust] = useState(0);
  // GameBanana 市场绑定弹窗
  const [bindingGame, setBindingGame] = useState<Game | null>(null);
  const [bindGameId, setBindGameId] = useState("");
  const [bindCatId, setBindCatId] = useState("");
  // 添加游戏弹窗（选择类型：XXMI / PAK）
  const [addOpen, setAddOpen] = useState(false);
  const [addType, setAddType] = useState<"xxmi" | "pak">("xxmi");
  const [pakName, setPakName] = useState("");
  const [pakRepo, setPakRepo] = useState("");
  const [addBusy, setAddBusy] = useState(false);
  const [addError, setAddError] = useState("");

  function openAddDialog() {
    setAddType("xxmi");
    setPakName("");
    setPakRepo("");
    setAddError("");
    setAddOpen(true);
  }

  async function choosePakRepo() {
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked === "string") setPakRepo(picked);
    } catch (e) {
      setAddError(String(e));
    }
  }

  async function submitPakGame() {
    if (addBusy) return;
    if (!pakName.trim()) {
      setAddError("请输入游戏名称");
      return;
    }
    if (!pakRepo) {
      setAddError("请选择 Mod 仓库文件夹");
      return;
    }
    setAddBusy(true);
    setAddError("");
    try {
      const created = await invoke<Game>("add_pak_game", { name: pakName.trim(), repo: pakRepo });
      setAddOpen(false);
      await onRefreshGames();
      onPakGameAdded(created.id);
    } catch (e) {
      setAddError(String(e));
    } finally {
      setAddBusy(false);
    }
  }

  const loadBuiltins = () => {
    invoke<BuiltinGameInfo[]>("list_builtin_games")
      .then(setBuiltins)
      .catch(() => setBuiltins([]));
  };

  useEffect(() => {
    loadBuiltins();
  }, [games]);

  useEffect(() => {
    invoke<Record<string, string>>("get_custom_game_covers")
      .then(setCovers)
      .catch(() => setCovers({}));
  }, [bust]);

  // 合并：内置游戏（排除已隐藏）+ 用户自行添加的非内置游戏
  const builtinIds = new Set(builtins.map((b) => b.id));
  const visibleBuiltins = builtins.filter((b) => !b.hidden);
  const hiddenBuiltins = builtins.filter((b) => b.hidden);
  const cards: {
    id: string;
    name: string;
    modsPath: string;
    gbGameId: number;
    isBuiltin: boolean;
  }[] = [
    ...visibleBuiltins.map((b) => ({
      id: b.id,
      name: b.name,
      modsPath: b.mods_path,
      gbGameId: 0,
      isBuiltin: true,
    })),
    ...games
      .filter((g) => !builtinIds.has(g.id))
      .map((g) => ({
        id: g.id,
        name: g.name,
        modsPath: g.mods_path,
        gbGameId: g.gb_game_id ?? 0,
        isBuiltin: false,
      })),
  ];

  async function commitRename() {
    const id = editingId;
    const next = editValue.trim();
    setEditingId("");
    if (!id || !next) return;
    try {
      await invoke("rename_game", { id, name: next });
      await onRefreshGames();
      loadBuiltins();
    } catch (e) {
      alert(`重命名失败：${String(e)}`);
    }
  }

  /** 打开 GameBanana 市场绑定弹窗 */
  function openBinding(g: Game) {
    setBindingGame(g);
    setBindGameId(g.gb_game_id ? String(g.gb_game_id) : "");
    setBindCatId(g.gb_category_id ? String(g.gb_category_id) : "");
  }

  /** 保存市场绑定（游戏 ID 必填；分类根 ID 可留空，留空则按游戏 ID 列顶层分类） */
  async function commitBinding() {
    if (!bindingGame) return;
    const gid = Number(bindGameId.trim());
    const cid = bindCatId.trim() === "" ? 0 : Number(bindCatId.trim());
    if (!Number.isInteger(gid) || gid <= 0) {
      alert("GameBanana 游戏 ID 必须是正整数");
      return;
    }
    if (!Number.isInteger(cid) || cid < 0) {
      alert("分类根 ID 必须是非负整数");
      return;
    }
    try {
      await invoke("set_game_market_binding", {
        id: bindingGame.id,
        gbGameId: gid,
        gbCategoryId: cid,
      });
      setBindingGame(null);
      await onRefreshGames();
    } catch (e) {
      alert(`绑定失败：${String(e)}`);
    }
  }

  async function pickCover(id: string) {
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp", "bmp"] }],
      });
      if (typeof picked !== "string") return;
      await invoke("set_game_cover", { id, imagePath: picked });
      setBust((b) => b + 1);
    } catch (e) {
      alert(`更换封面失败：${String(e)}`);
    }
  }

  /** 统一移除：内置游戏走隐藏（可恢复），自定义游戏走真正移除 */
  async function removeCard(id: string) {
    if (builtinIds.has(id)) {
      await hideGame(id);
    } else {
      await onRemoveGame(id);
    }
  }

  /** 隐藏内置游戏（可从底部恢复） */
  async function hideGame(id: string) {
    try {
      await invoke("hide_builtin_game", { id });
      loadBuiltins();
      await onRefreshGames();
    } catch (e) {
      alert(`隐藏失败：${String(e)}`);
    }
  }

  /** 恢复显示隐藏的游戏 */
  async function unhideGame(id: string) {
    try {
      await invoke("unhide_builtin_game", { id });
      loadBuiltins();
      await onRefreshGames();
    } catch (e) {
      alert(`恢复失败：${String(e)}`);
    }
  }

  return (
    <div className="view">
      <div className="view-header">
        <div>
          <h2>切换游戏</h2>
          <div className="subtitle">
            已支持 {cards.length} 个游戏 · 在「系统设置 → 当前游戏」里配置各游戏的 Mods 路径
          </div>
        </div>
        <button className="primary" onClick={openAddDialog}>＋ 添加其他游戏</button>
      </div>

      <div className="games-hint">
        <span className="games-hint-icon">💡</span>
        <div>
          <div className="games-hint-title">切换游戏后到系统设置配置 Mods 路径</div>
          <div className="games-hint-text">
            XXMI 游戏请在「系统设置 → 当前游戏」中配置 <strong>Mods</strong> 文件夹，
            例如 <code>XXMI MODS\EndField Game\Mods</code>；PAK 游戏（如异环与自行添加的 PAK 游戏）使用独立的
            <strong> Mod 仓库</strong>与<strong>游戏生效目录</strong>，添加后请到系统设置选择生效目录。
          </div>
        </div>
      </div>

      <div className="game-grid">
        {cards.map((g) => {
          const isActive = g.id === activeGameId;
          return (
            <div
              key={g.id}
              className={`game-card ${isActive ? "active" : ""}`}
            >
              <div className="game-cover">
                <GameCover
                  gameId={g.id}
                  fallback={g.name}
                  customPath={covers[g.id]}
                  bust={bust}
                />
                {isActive && <span className="game-active-tag">当前游戏</span>}
                <button
                  className="cover-edit-btn"
                  title="更换游戏封面"
                  onClick={(e) => {
                    e.stopPropagation();
                    pickCover(g.id);
                  }}
                >
                  📷
                </button>
              </div>
              <div className="game-body">
                {editingId === g.id ? (
                  <input
                    className="game-name-input"
                    autoFocus
                    value={editValue}
                    onChange={(e) => setEditValue(e.target.value)}
                    onBlur={() => setEditingId("")}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        commitRename();
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        setEditingId("");
                      }
                    }}
                    maxLength={40}
                  />
                ) : (
                  <div className="game-name">
                    <span className="game-name-text">{g.name}</span>
                    <button
                      className="name-edit-btn game-name-edit"
                      title="重命名游戏"
                      onClick={() => {
                        setEditingId(g.id);
                        setEditValue(g.name);
                      }}
                    >
                      ✏️
                    </button>
                  </div>
                )}

                <div className="game-actions">
                  {isActive ? (
                    <>
                      <button className="ghost" disabled>已是当前游戏</button>
                      <button className="danger" onClick={() => removeCard(g.id)}>
                        移除 / 隐藏
                      </button>
                    </>
                  ) : (
                    <>
                      <button className="primary" onClick={() => onSwitch(g.id)}>
                        切换到此游戏
                      </button>
                      <button className="danger" onClick={() => removeCard(g.id)}>
                        移除 / 隐藏
                      </button>
                    </>
                  )}
                  {!g.isBuiltin && (
                    <button
                      className="game-bind-btn"
                      title="绑定 GameBanana 游戏 ID 后即可使用 Mod 市场"
                      onClick={() => {
                        const full = games.find((x) => x.id === g.id);
                        if (full) openBinding(full);
                      }}
                    >
                      {g.gbGameId ? `🛒 市场已绑定 (${g.gbGameId})` : "🛒 绑定市场"}
                    </button>
                  )}
                </div>
              </div>
            </div>
          );
        })}

        {cards.length === 0 && (
          <div className="empty-hint">没有可见的游戏，可从下方恢复被隐藏的</div>
        )}
      </div>

      {/* 已隐藏的游戏（可恢复） */}
      {hiddenBuiltins.length > 0 && (
        <div className="hidden-games">
          <div className="hidden-games-title">
            已隐藏 ({hiddenBuiltins.length})
          </div>
          <div className="hidden-games-list">
            {hiddenBuiltins.map((c) => (
              <div key={c.id} className="hidden-game-item">
                <span className="hidden-game-name">{c.name}</span>
                <button onClick={() => unhideGame(c.id)}>恢复显示</button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* GameBanana 市场绑定弹窗 */}
      {bindingGame && (
        <div className="market-binding-mask" onClick={() => setBindingGame(null)}>
          <div className="market-binding" onClick={(e) => e.stopPropagation()}>
            <button className="market-binding-close" onClick={() => setBindingGame(null)} title="关闭">✕</button>
            <h3>🛒 绑定 GameBanana 市场</h3>
            <p className="market-binding-hint">
              为「{bindingGame.name}」绑定 GameBanana 游戏后，Mod 市场即可检索该游戏的 Mod。
              打开该游戏的 GameBanana 页面（如 <code>gamebanana.com/games/8552</code>），URL 里的数字就是游戏 ID。
            </p>
            <label className="market-binding-row">
              <span>游戏 ID <em>必填</em></span>
              <input
                type="number"
                min={1}
                value={bindGameId}
                placeholder="例如 8552"
                onChange={(e) => setBindGameId(e.target.value)}
              />
            </label>
            <label className="market-binding-row">
              <span>分类根 ID <em>可留空</em></span>
              <input
                type="number"
                min={0}
                value={bindCatId}
                placeholder="留空则按游戏 ID 列出分类"
                onChange={(e) => setBindCatId(e.target.value)}
              />
            </label>
            <p className="market-binding-hint">
              分类根 ID 用于展示角色分类列表（如原神的 18140）。留空时会自动列出 GameBanana 顶层分类，同样可以浏览和下载。
            </p>
            <div className="market-binding-actions">
              <button onClick={() => setBindingGame(null)}>取消</button>
              <button className="primary" onClick={commitBinding}>保存绑定</button>
            </div>
          </div>
        </div>
      )}

      {/* 添加游戏弹窗：先选择模组类型，再填写对应信息 */}
      {addOpen && (
        <div className="modal-overlay" onClick={() => { if (!addBusy) setAddOpen(false); }}>
          <div className="modal" role="dialog" aria-modal="true" aria-label="添加游戏" onClick={(e) => e.stopPropagation()} style={{ width: "min(580px, 92vw)", maxWidth: 580 }}>
            <div className="modal-head"><h3>添加游戏</h3></div>
            <div className="exit-body" style={{ padding: "18px 20px", display: "flex", flexDirection: "column", gap: 14 }}>
              <div style={{ display: "flex", gap: 10 }}>
                {([
                  { key: "xxmi", title: "XXMI 模组游戏", desc: "Mods\\角色\\Mod 目录结构，用 DISABLED_ 前缀启停" },
                  { key: "pak", title: "PAK 模组游戏", desc: "基于目录联接：Mod 实体存于仓库，启用时在生效位置建立联接" },
                ] as const).map((opt) => (
                  <button
                    key={opt.key}
                    type="button"
                    onClick={() => { setAddType(opt.key); setAddError(""); }}
                    style={{
                      flex: 1, minWidth: 0, textAlign: "left", padding: "12px 14px", borderRadius: 10, cursor: "pointer",
                      color: "var(--text)", overflowWrap: "anywhere", whiteSpace: "normal", height: "auto",
                      border: addType === opt.key ? "1px solid var(--accent)" : "1px solid var(--border)",
                      background: addType === opt.key ? "var(--bg-hover)" : "var(--bg-elevated)",
                    }}
                  >
                    <div style={{ fontWeight: 600, marginBottom: 4 }}>{opt.title}</div>
                    <div style={{ fontSize: 12, color: "var(--text-dim)", lineHeight: 1.5, overflowWrap: "anywhere" }}>{opt.desc}</div>
                  </button>
                ))}
              </div>
              {addType === "xxmi" ? (
                <>
                  <p className="confirm-text">选择该游戏的 <strong>Mods</strong> 文件夹（例如 <code>XXMI MODS\EndField Game\Mods</code>）。程序会根据上级目录名识别内置游戏，无法识别时以目录名创建自定义游戏。</p>
                  <div className="modal-actions">
                    <button onClick={() => setAddOpen(false)}>取消</button>
                    <button className="primary" onClick={() => { setAddOpen(false); onAddGame(); }}>选择 Mods 文件夹</button>
                  </div>
                </>
              ) : (
                <>
                  <label style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                    <span>游戏名称</span>
                    <input className="import-name-input" value={pakName} maxLength={40} placeholder="例如：某某游戏" onChange={(e) => setPakName(e.target.value)} />
                  </label>
                  <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                    <span>Mod 仓库</span>
                    <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <span className="download-dir-path" style={{ flex: 1, minWidth: 0 }} title={pakRepo}>{pakRepo || "（尚未选择）"}</span>
                      <button type="button" className="panel-btn" onClick={() => void choosePakRepo()}>📁 选择文件夹</button>
                    </div>
                  </div>
                  <p className="confirm-text">本管理器对 PAK Mod 采用 <strong>Windows 目录联接（Junction）</strong>方式管理：Mod 实体统一存放在 <strong>Mod 仓库</strong>中（每个角色一个子文件夹，每个 Mod 一个文件夹）；启用时，在 <strong>Mod 实际生效位置</strong>（游戏读取 PAK Mod 的目录，设置中称为「Mod 生效目录」）为已启用的 Mod 建立指向仓库的目录联接，停用时移除联接。因此需要分别设置 Mod 仓库与 Mod 实际生效位置：添加时先选择一个已存在的独立文件夹作为 Mod 仓库，添加后会被引导去系统设置选择 Mod 实际生效位置。</p>
                  {addError && <p role="alert">{addError}</p>}
                  <div className="modal-actions">
                    <button disabled={addBusy} onClick={() => setAddOpen(false)}>取消</button>
                    <button className="primary" disabled={addBusy || !pakName.trim() || !pakRepo} onClick={() => void submitPakGame()}>{addBusy ? "添加中…" : "添加游戏"}</button>
                  </div>
                </>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

// ===== 游戏封面组件（使用前端静态资源） =====
const GAME_COVERS: Record<string, string> = {
  endfield: "/games/endfield.png",
  starrail: "/games/starrail.png",
  wuthering: "/games/wuthering.png",
  zenless: "/games/zenless.png",
  neverness: "/games/neverness.webp",
};

function GameCover({
  gameId,
  fallback,
  customPath,
  bust,
}: {
  gameId: string;
  fallback: string;
  customPath?: string;
  bust?: number;
}) {
  const [failed, setFailed] = useState(false);
  const src = customPath
    ? convertFileSrc(customPath) + (bust ? `?v=${bust}` : "")
    : GAME_COVERS[gameId];
  if (!src || failed) {
    return <div className="game-cover-fallback">{fallback.slice(0, 4)}</div>;
  }
  return (
    <img
      src={src}
      alt={fallback}
      className="game-cover-img"
      onError={() => setFailed(true)}
    />
  );
}

// ===== 设置视图 =====
/** 检查更新接口的返回结构（check_app_update 命令） */
type AppUpdateInfo = {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseUrl: string;
  downloadUrl: string;
  publishedAt: string;
  notes: string;
};

/** 「关于」页面 */
function AboutView() {
  const AUTHOR_URL = "https://github.com/KobayashiWakaba1211";
  /** 项目仓库（开源主页 / 发布页入口） */
  const REPO_URL = "https://github.com/KobayashiWakaba1211/KobayashiWakaba-ModManager";
  // 版本号从运行时读取（tauri.conf.json 的 version），避免手动同步遗漏；
  // 读取失败时回退到打包时的常量（tauri build 会注入 TAURI_ENV_* ？不可靠，故再留一份手写兜底）
  const FALLBACK_VERSION = "0.6.2";
  const [appVersion, setAppVersion] = useState(FALLBACK_VERSION);

  // 完整许可清单：悬浮预览 + 点击打开 txt
  const [licText, setLicText] = useState("");
  const [licHover, setLicHover] = useState(false);
  const [licPop, setLicPop] = useState<React.CSSProperties>({});
  const [licErr, setLicErr] = useState("");
  const licBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    getVersion()
      .then((v) => {
        if (v) setAppVersion(v);
      })
      .catch(() => {});
    invoke<string>("get_license_text")
      .then((t) => setLicText(t || ""))
      .catch(() => {});
  }, []);

  // 悬浮面板用 fixed 定位，避免被滚动容器裁切
  function showLicPop() {
    const el = licBtnRef.current;
    if (el) {
      const r = el.getBoundingClientRect();
      const width = Math.min(720, window.innerWidth - 32);
      const left = Math.max(16, Math.min(r.left, window.innerWidth - width - 16));
      const spaceBelow = window.innerHeight - r.bottom - 16;
      const openUp = spaceBelow < 320 && r.top > spaceBelow;
      setLicPop(
        openUp
          ? { left, bottom: window.innerHeight - r.top + 8, width }
          : { left, top: r.bottom + 8, width },
      );
    }
    setLicHover(true);
  }

  useEffect(() => {
    if (!licHover) return;
    const close = () => setLicHover(false);
    document.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
    };
  }, [licHover]);

  function openLicenses() {
    setLicErr("");
    invoke<string>("open_license_file").catch((e) => setLicErr(String(e)));
  }

  // ===== 检查更新 =====
  const [updChecking, setUpdChecking] = useState(false);
  const [updInfo, setUpdInfo] = useState<AppUpdateInfo | null>(null);
  const [updErr, setUpdErr] = useState("");
  // 项目仓库按钮的打开失败提示
  const [repoErr, setRepoErr] = useState("");

  function checkUpdate() {
    if (updChecking) return;
    setUpdChecking(true);
    setUpdErr("");
    setUpdInfo(null);
    invoke<AppUpdateInfo>("check_app_update")
      .then(setUpdInfo)
      .catch((e) => setUpdErr(String(e)))
      .finally(() => setUpdChecking(false));
  }

  const features = [
    {
      icon: "👤",
      title: "角色一览",
      desc: "大量借鉴了 QAQM 的 UI 设计与功能，用于管理 Mod 的作用对象。卡片拖动排序需先在顶部选择「自定义」。",
    },
    {
      icon: "🛒",
      title: "Mod 市场",
      desc: "完全借鉴 IMM 的市场设计思路，调用 GameBanana 官方 API，支持一键下载安装、更新检测，以及「仅下载」。",
    },
    {
      icon: "💾",
      title: "预设配置",
      desc: "保存当前 Mod 的启用与禁用状态，方便在不同预设之间快速切换。",
    },
    {
      icon: "🎮",
      title: "切换游戏",
      desc: "默认支持五款游戏，也可自行添加。需在系统设置中配置该游戏的 Mod 文件夹与游戏程序路径。",
    },
    {
      icon: "🚀",
      title: "启动游戏",
      desc: "仿照 QAQM 制作的启动功能，需在系统设置中配置 XXMI Launcher 路径（全局，设置一次即可）。",
    },
  ];

  return (
    <div className="view">
      <div className="view-header">
        <div>
          <h2>关于</h2>
          <div className="subtitle">应用介绍、功能说明与作者信息</div>
        </div>
      </div>

      <div className="about-body">
        {/* 应用简介 */}
        <section className="about-section">
          <h3 className="settings-section-title">应用简介</h3>
          <div className="about-card">
            <div className="about-head">
              <img
                className="about-avatar"
                src="/about/avatar.jpg"
                alt="作者头像"
                draggable={false}
              />
              <div className="about-head-text">
                <div className="about-head-row">
                  <div className="about-logo">小林若葉Manager</div>
                  <span className="about-version">v{appVersion}</span>
                </div>
              </div>
            </div>
            <p className="about-text">
              本应用主要用于管理 XXMI 模组。开发灵感来自 IMM 与 QAQM，在两者基础上取长补短、融合而成。
            </p>
            <p className="about-text">
              开发本意是降低使用门槛，让刚接触模组的新手也能轻松使用。
            </p>

            {/* 检查更新 + 项目仓库 */}
            <div className="update-row">
              <button className="panel-btn" onClick={checkUpdate} disabled={updChecking}>
                {updChecking ? "检查中…" : "🔄 检查更新"}
              </button>
              <button
                className="panel-btn"
                title={REPO_URL}
                onClick={() => {
                  setRepoErr("");
                  void openUrl(REPO_URL).catch((e) => setRepoErr(String(e)));
                }}
              >
                📦 项目仓库
              </button>
              {repoErr && <span className="update-err">打开失败：{repoErr}</span>}
              {updInfo && !updErr && (
                <span className={updInfo.hasUpdate ? "update-ok" : "update-latest"}>
                  {updInfo.hasUpdate
                    ? `发现新版本 v${updInfo.latestVersion}（当前 v${updInfo.currentVersion}）`
                    : `已是最新版本（v${updInfo.currentVersion}）`}
                </span>
              )}
              {updErr && <span className="update-err">检查失败：{updErr}</span>}
            </div>
            {updInfo?.hasUpdate && (
              <div className="update-panel">
                <div className="update-panel-head">
                  <span>
                    v{updInfo.latestVersion} · {updInfo.publishedAt || "发布日期未知"}
                  </span>
                  <button
                    className="panel-btn primary"
                    onClick={() => openUrl(updInfo.downloadUrl).catch(() => {})}
                    title={updInfo.downloadUrl}
                  >
                    ⬇ 下载安装包
                  </button>
                  <button
                    className="panel-btn"
                    onClick={() => openUrl(updInfo.releaseUrl).catch(() => {})}
                  >
                    打开发布页
                  </button>
                </div>
                {updInfo.notes && <pre className="update-notes">{updInfo.notes}</pre>}
              </div>
            )}
          </div>
        </section>

        {/* 主要功能 */}
        <section className="about-section">
          <h3 className="settings-section-title">主要功能</h3>
          <div className="about-grid">
            {features.map((f, i) => (
              <div className="about-feature" key={i}>
                <div className="about-feature-icon">{f.icon}</div>
                <div className="about-feature-text">
                  <div className="about-feature-title">{f.title}</div>
                  <div className="about-feature-desc">{f.desc}</div>
                </div>
              </div>
            ))}
          </div>
        </section>

        {/* 更新日志 */}
        <section className="about-section">
          <h3 className="settings-section-title">更新日志</h3>
          <div className="about-card">
            <p className="about-text">
              <strong>v0.6.2（EFF 更新接管与目录联接兜底）</strong>
            </p>
            <ul className="about-list">
              <li>
                EFF 支持<strong>一键更新</strong>：在更新弹窗或设置页点击即可从官方 Release 下载并替换加载器组件，
                校验包内版本后写入，<strong>保留现有 plugin\eff.ini、mods 与 state.ini</strong>，旧文件备份为
                <code> *.emm-backup</code>，游戏运行中会拒绝更新；
              </li>
              <li>
                切换到终末地时（每次启动一次）<strong>自动检查 EFF 更新</strong>，有新版本弹窗提示，检测失败在底部提示；
                顶栏新增「🔄 检测 EFF 更新」按钮可随时主动检测；
              </li>
              <li>
                设置页「目录联接功能」改为<strong>开关</strong>，可随时开启或关闭 <code>allow_mod_junctions</code>
                （修改前备份）；检测到 EFF 更新重置该开关且存在联接时会弹窗提示重新开启；
              </li>
              <li>
                内置<strong>原神角色缩略图</strong>（69 个角色），随包自动补齐缺失的角色封面，已有封面不覆盖。
              </li>
            </ul>
          </div>
          <div className="about-card">
            <p className="about-text">
              <strong>v0.6.1（EFF 模组管理补全）</strong>
            </p>
            <ul className="about-list">
              <li>
                EFF Mod 支持<strong>自定义缩略图</strong>：拖入或 Ctrl+V 粘贴图片即可设置（存为仓库内
                <code> _cover.png</code>），优先于 Mod 自带预览图，体验与 XXMI 一致；
              </li>
              <li>
                EFF Mod 支持<strong>跨角色迁移</strong>（列表 ⇄）：装错角色可一键纠正，目标角色文件夹不存在时自动创建，
                移空后清理源文件夹；已启用的 Mod 自动重建目录联接，游戏运行时会提示先关闭游戏；
              </li>
              <li>
                EFF Mod 支持<strong>删除</strong>（列表 ✕ / 详情「🗑 删除」）：移入回收站可恢复，已启用时先移除目录联接，
                备注与置顶等记录同步清理；
              </li>
              <li>
                修复移动 Mod 后偶发界面渲染错误，删除成功/失败提示改为底部 Toast 显示。
              </li>
            </ul>
          </div>
          <div className="about-card">
            <p className="about-text">
              <strong>v0.6.0（终末地 EFF 加载器支持）</strong>
            </p>
            <ul className="about-list">
              <li>
                终末地新增 <strong>EFF 加载器</strong>支持：EFF Mod 与 XXMI Mod 在同一角色下统一管理，
                启用/停用通过 Windows <strong>目录联接</strong>完成，Mod 实体统一存放在 EFF 仓库，原始文件不进游戏目录；
              </li>
              <li>
                按 Mod <strong>内容</strong>自动识别所属角色（不依赖文件夹名），导入时自动归档；生效目录中的实体
                EFF Mod 可一键迁移到仓库并在原位换成联接；
              </li>
              <li>
                拖拽 / 批量导入时<strong>自动检测 Mod 类型</strong>，疑似 EFF 的 Mod 可在弹窗内二次选择按 EFF 或
                XXMI 导入，错放与错配均有提醒；
              </li>
              <li>
                同一角色同时启用 XXMI 与 EFF 的 Mod 时<strong>弹窗提醒</strong>（该组合可能导致游戏崩溃，不阻止继续）；
                角色一览新增「⚠ 双加载器」标记与筛选，一键找出所有危险组合；
              </li>
              <li>
                新增「📖 终末地 EFF 模组必看」须知悬浮窗（首次配置后自动展示一次），内置
                <strong> EFF 官方模组管理器</strong>推荐入口；
              </li>
              <li>关于页新增「项目仓库」入口。</li>
            </ul>
          </div>
        </section>

        {/* 使用说明 / 注意事项 */}
        <section className="about-section">
          <h3 className="settings-section-title">使用说明</h3>
          <div className="about-card">
            <ul className="about-list">
              <li>
                由于继承了 <strong>QAQM 的 Mod 结构</strong>，可以直接接管 QAQM 已有的配置，无需重新整理 Mod 目录。
              </li>
              <li>
                旧版 Persist Bridge 缓存功能已暂时移除；已有桥接文件和备份不会自动删除或还原。
              </li>
            </ul>
          </div>
        </section>

        {/* 开源组件与许可 */}
        <section className="about-section">
          <h3 className="settings-section-title">开源组件与许可</h3>
          <div className="about-card">
            <ul className="about-list">
              <li>
                解压能力全部内置（zip / 7z / rar），<strong>无需安装 7-Zip、Bandizip 或 WinRAR</strong>，拿到手即可直接用。
              </li>
              <li>
                RAR 解压使用 UnRAR 源码静态编译，依据其许可声明：
                <span className="about-license">
                  UnRAR source code may be used in any software to handle RAR archives without
                  limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible
                  archiver and to re-create RAR compression algorithm, which is proprietary.
                </span>
                Copyright © Alexander Roshal。
              </li>
              <li>
                其余组件以 <strong>MIT / Apache-2.0</strong> 为主，另含 MPL-2.0、ISC、BSD-3-Clause、
                Unicode-3.0、Zlib 等宽松或弱著佐权许可，<strong>不含 GPL / AGPL</strong>。前端使用 React 19 与 Tauri 2。
              </li>
            </ul>
          </div>
          <div className="about-license-actions">
            <button
              ref={licBtnRef}
              className="about-license-link"
              onMouseEnter={showLicPop}
              onMouseLeave={() => setLicHover(false)}
              onFocus={showLicPop}
              onBlur={() => setLicHover(false)}
              onClick={openLicenses}
              title="点击用系统默认程序打开完整清单 txt"
            >
              📄 完整清单
            </button>
            <span className="about-license-hint">悬浮预览 · 点击打开 txt</span>
          </div>
          {licErr && <p className="about-footnote">打开失败：{licErr}</p>}
          {licHover && (
            <div className="about-license-pop" style={licPop} onMouseLeave={() => setLicHover(false)}>
              <div className="about-license-pop-head">
                完整清单预览（{licText ? `${licText.split("\n").length} 行` : "加载中…"}）· 点击上方按钮打开 txt
              </div>
              <pre className="about-license-pre">{licText || "加载中…"}</pre>
            </div>
          )}
        </section>

        {/* 作者与链接 */}
        <section className="about-section">
          <h3 className="settings-section-title">作者与链接</h3>
          <div className="about-card about-links">
            <button
              className="about-link-row"
              title="跳转作者主页"
              onClick={() => openUrl(AUTHOR_URL).catch(() => {})}
            >
              <span className="about-link-icon">🐙</span>
              <span className="about-link-label">作者主页</span>
              <span className="about-link-value">github.com/KobayashiWakaba1211 ↗</span>
            </button>
            <div className="about-link-row about-link-row-static">
              <span className="about-link-icon">📦</span>
              <span className="about-link-label">技术栈</span>
              <span className="about-link-value">Tauri 2 · React 19 · TypeScript</span>
            </div>
          </div>
          <p className="about-footnote">感谢使用。问题反馈与建议可通过作者主页联系。</p>
        </section>
      </div>
    </div>
  );
}

// ===== 个性化视图 =====
function PersonalizationView({
  cardSize,
  onCardSizeChange,
  galleryCardSize,
  onGalleryCardSizeChange,
  marketHeroScale,
  onMarketHeroScaleChange,
  marketCardSize,
  onMarketCardSizeChange,
}: {
  cardSize: number;
  onCardSizeChange: (size: number) => void;
  galleryCardSize: number;
  onGalleryCardSizeChange: (size: number) => void;
  marketHeroScale: number;
  onMarketHeroScaleChange: (size: number) => void;
  marketCardSize: number;
  onMarketCardSizeChange: (size: number) => void;
}) {
  // 主题偏好（深色/浅色/跟随系统）：立即应用到 <html data-theme> 并持久化
  const [themePref, setThemePref] = useState<ThemePref>(
    () => (localStorage.getItem("emm-theme-pref") as ThemePref) || "system",
  );
  // 跟随系统档：停留在本页时系统切换深浅色也要实时跟随
  useEffect(() => {
    if (themePref !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyThemePref("system");
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [themePref]);
  function changeThemePref(next: ThemePref) {
    setThemePref(next);
    localStorage.setItem("emm-theme-pref", next);
    applyThemePref(next);
  }

  return (
    <div className="view">
      <div className="view-header">
        <div>
          <h2>个性化</h2>
          <div className="subtitle">主题配色与各处卡片显示大小</div>
        </div>
      </div>

      <div className="settings-section">
        <h3 className="settings-section-title">主题</h3>
        <div className="persist-card">
          <div className="cache-size-row">
            <label>配色主题：</label>
            <div className="theme-toggle">
              <button
                className={themePref === "dark" ? "active" : ""}
                onClick={() => changeThemePref("dark")}
              >
                🌙 深色
              </button>
              <button
                className={themePref === "light" ? "active" : ""}
                onClick={() => changeThemePref("light")}
              >
                ☀️ 浅色
              </button>
              <button
                className={themePref === "system" ? "active" : ""}
                onClick={() => changeThemePref("system")}
              >
                🖥️ 跟随系统
              </button>
            </div>
            <p className="cache-size-hint">
              界面配色主题。「跟随系统」会随 Windows 的深色/浅色模式实时切换。切换立即生效并自动保存。
            </p>
          </div>
        </div>
      </div>

      <div className="settings-section">
        <h3 className="settings-section-title">卡片大小</h3>
        <div className="persist-card">
          <div className="cache-size-row">
            <label>
              角色卡片大小：
              <strong>{cardSize}px</strong>
            </label>
            <input
              type="range"
              min={120}
              max={260}
              step={2}
              value={cardSize}
              onChange={(e) => onCardSizeChange(Number(e.target.value))}
            />
            <p className="cache-size-hint">
              角色一览卡片的显示宽度（{120}~{260}px）。行数和列数会随窗口大小和卡片大小自动增减，改动立即生效。
            </p>
          </div>
          <div className="cache-size-row">
            <label>
              画廊卡片大小：
              <strong>{galleryCardSize}px</strong>
            </label>
            <input
              type="range"
              min={140}
              max={320}
              step={2}
              value={galleryCardSize}
              onChange={(e) => onGalleryCardSizeChange(Number(e.target.value))}
            />
            <p className="cache-size-hint">
              角色详情页画廊视图的 Mod 卡片宽度（{140}~{320}px）。改动立即生效。
            </p>
          </div>
          <div className="cache-size-row">
            <label>
              市场大卡片大小：
              <strong>{marketHeroScale}%</strong>
            </label>
            <input
              type="range"
              min={40}
              max={100}
              step={5}
              value={marketHeroScale}
              onChange={(e) => onMarketHeroScaleChange(Number(e.target.value))}
            />
            <p className="cache-size-hint">
              Mod 市场首页顶部轮播推荐卡片的显示大小（{40}~{100}%，相对内容区宽度）。等比缩放：宽度变，高度按 11:4 比例跟随，卡片居中、两侧留白，封面不会变形。改动立即生效。
            </p>
          </div>
          <div className="cache-size-row">
            <label>
              市场小卡片大小：
              <strong>{marketCardSize}px</strong>
            </label>
            <input
              type="range"
              min={150}
              max={320}
              step={2}
              value={marketCardSize}
              onChange={(e) => onMarketCardSizeChange(Number(e.target.value))}
            />
            <p className="cache-size-hint">
              Mod 市场 Mod 网格卡片的显示宽度（{150}~{320}px），与「角色卡片大小」相同的自适应方式：列数随窗口宽度自动增减。改动立即生效。
            </p>
          </div>
        </div>
      </div>
    </div>
  );
}

function SettingsView({
  downloadDir,
  onChangeDownloadDir,
  activeGameName,
  activeGameId,
  isPak,
  activeGame,
  pakActive,
  pakRoot,
  onPakRootChange,
  pakDisabled,
  pakPathError,
  onPakDisabledChange,
  onChangePakRepo,
  onSelectPakActiveDir,
  onSelectPakLauncher,
  onClearPakLauncher,
  activeModsPath,
  onChangeModsPath,
  xxmiPath,
  onChangeXxmiPath,
  launchConfig,
  onSaveLaunchConfig,
  effState,
  effLatest,
  effUpdating,
  onEffApplyUpdate,
  onEffSetRepo,
  effJunctionBusy,
  onEffToggleJunctions,
  onEffMigrate,
  onEffChooseActive,
}: {
  downloadDir: string;
  onChangeDownloadDir: () => void;
  activeGameName: string;
  activeGameId: string;
  isPak: boolean;
  activeGame: Game | null;
  pakActive: string;
  pakRoot: string;
  onPakRootChange: (path: string) => void;
  pakDisabled: string;
  pakPathError: string;
  onPakDisabledChange: (path: string) => void;
  /** 自定义 PAK 游戏：更改 Mod 仓库 */
  onChangePakRepo: () => void;
  /** 自定义 PAK 游戏：选择/更改 Mod 生效目录 */
  onSelectPakActiveDir: () => void;
  /** 自定义 PAK 游戏：选择启动程序 */
  onSelectPakLauncher: () => void;
  /** 自定义 PAK 游戏：清除启动程序 */
  onClearPakLauncher: () => void;
  activeModsPath: string;
  onChangeModsPath: () => void;
  xxmiPath: string;
  onChangeXxmiPath: () => void;
  launchConfig: LaunchConfig | null;
  onSaveLaunchConfig: (patch: {
    game_path?: string;
    launcher_path?: string;
    giml_path?: string;
    launch_mode?: string;
    launch_args?: string;
  }) => void;
  /** 终末地：EFF 状态（null = 当前游戏不是终末地） */
  effState: EffState | null;
  /** 终末地：最近一次 EFF 加载器更新检查结果（null = 尚未检查/非终末地） */
  effLatest: EffUpdateInfo | null;
  /** 终末地：EFF 一键更新进行中 */
  effUpdating: boolean;
  /** 终末地：一键更新 EFF 加载器 */
  onEffApplyUpdate: () => void;
  /** 终末地：设置/更改 EFF 仓库 */
  onEffSetRepo: () => void;
  /** 终末地：设置页目录联接开关写入 eff.ini 进行中 */
  effJunctionBusy: boolean;
  /** 终末地：开关目录联接（写入 eff.ini 的 allow_mod_junctions，带确认与备份） */
  onEffToggleJunctions: (enabled: boolean) => void;
  /** 终末地：迁移生效目录中的实体 EFF Mod */
  onEffMigrate: () => void;
  /** 终末地：手动指定 EFF 生效目录 */
  onEffChooseActive: () => void;
}) {
  const [auroraPath, setAuroraPath] = useState(() => localStorage.getItem("emm.neverness.aurora_launcher") || "");
  const [auroraError, setAuroraError] = useState("");
  const [pakRootSelectionError, setPakRootSelectionError] = useState("");
  const [pakMigrationBusy, setPakMigrationBusy] = useState(false);
  const [pakMigrationMessage, setPakMigrationMessage] = useState("");
  const [pakProgress, setPakProgress] = useState<{ done: number; total: number; current: string; result: string } | null>(null);
  async function setupPakRepository(activePath: string, mode: "auto" | "setup" | "check" = "auto") {
    let repo = mode === "setup" ? "" : pakDisabled;
    if (mode === "check" && !repo) {
      setPakMigrationMessage("请先设置 Mod 仓库，再检查迁移。");
      return;
    }
    if (!repo) {
      const legacy = localStorage.getItem("emm.pak.disabled") || "";
      if (legacy) {
        const useLegacy = await confirm(`检测到旧版禁用目录：\n${legacy}\n\n将复用它作为 Mod 仓库；原本禁用的 Mod 保持禁用。`, { title: "使用旧版禁用目录", kind: "info", okLabel: "使用此目录", cancelLabel: "自行选择" });
        if (useLegacy) repo = legacy;
      }
      if (!repo) {
        await message("请选择一个已存在的独立文件夹作为异环 Mod 仓库，不能选择游戏生效目录或其上级目录。", { title: "设置 Mod 仓库", kind: "info" });
        const picked = await open({ directory: true, multiple: false });
        if (typeof picked !== "string") return;
        repo = picked;
      }
    }
    const items = await invoke<{ character: string; name: string; conflict_in_repo: boolean }[]>("pak_list_unmanaged", { repo, active: activePath });
    if (mode !== "check") {
      await message("此后异环 Mod 的启用和禁用将通过 Windows 目录联接完成。Mod 实体保留在仓库中，游戏生效目录保留角色文件夹，每个已启用的 Mod 使用独立联接。", { title: "启停方式变更", kind: "info" });
      onPakDisabledChange(repo);
    }
    if (mode === "setup") { setPakMigrationMessage("仓库已设置；可点击检查迁移查看旧版文件。"); return; }
    if (!items.length) { setPakMigrationMessage("未发现需要迁移的旧版文件。"); return; }
    const descriptions = items.map((item) => `${item.character}/${item.name}${item.name ? "" : "（角色目录及散文件）"}${item.conflict_in_repo ? "（仓库路径类型冲突，将跳过）" : ""}`);
    const accepted = await confirm(`生效目录发现 ${items.length} 个实体目录：\n${descriptions.join("\n")}\n\n请先关闭游戏并自行备份，确保仓库及游戏所在磁盘有足够空间。同名目录合并，同路径文件以生效目录版本替换；原仓库目录备份在仓库的上一级；原生效目录暂存于 Paks 上一级，联接及文件校验成功后删除暂存原件，失败时保留或尝试恢复。类型冲突或链接异常会跳过。是否开始？`, { title: "确认迁移旧 Mod", kind: "warning", okLabel: "开始迁移", cancelLabel: "暂不迁移" });
    if (!accepted) { setPakMigrationMessage("迁移已取消，旧版实体 Mod 保持原位。可稍后在设置中重新检查。"); return; }
    const selected = items.filter((item) => !item.conflict_in_repo).map((item) => `${item.character}/${item.name}`);
    const skipped = items.filter((item) => item.conflict_in_repo).map((item) => `${item.character}/${item.name}（仓库同名冲突）`);
    let migrated = 0;
    setPakProgress({ done: 0, total: selected.length, current: "准备迁移", result: "" });
    for (let i = 0; i < selected.length; i++) {
      const name = selected[i];
      setPakProgress({ done: i, total: selected.length, current: name, result: "" });
      try {
        const result = await invoke<{ migrated: string[]; skipped: string[] }>("pak_migrate_legacy", { repo, active: activePath, selected: [name] });
        migrated += result.migrated.length;
        skipped.push(...result.skipped);
        if (!result.migrated.length && !result.skipped.length) skipped.push(`${name}（目录已变化，请重新检查）`);
      } catch (error) { skipped.push(`${name}（${String(error)}）`); }
      setPakProgress({ done: i + 1, total: selected.length, current: name, result: "" });
    }
    const summary = `迁移完成：${migrated} 项；跳过或失败：${skipped.length} 项。${skipped.length ? `\n\n${skipped.join("\n")}` : ""}\n\n联接验证成功后会清理原生效目录暂存；如发生异常，未清理的暂存可能保留在 Paks 上一级的 .pak-legacy-backup- 文件夹。被合并的原仓库目录备份保留在仓库上一级的 .pak-repo-backup- 文件夹中。`;
    setPakProgress({ done: selected.length, total: selected.length, current: "", result: summary });
  }
  async function runPakSetup(activePath: string, mode: "auto" | "setup" | "check" = "auto") {
    if (!activePath || pakMigrationBusy) return;
    setPakMigrationBusy(true); setPakMigrationMessage("");
    try { await setupPakRepository(activePath, mode); }
    catch (error) { setPakMigrationMessage(`设置或迁移失败：${String(error)}`); }
    finally { setPakMigrationBusy(false); }
  }
  async function choosePakLauncher() {
    try {
      const picked = await open({ multiple: false, filters: [{ name: "游戏启动程序", extensions: ["exe"] }] });
      if (typeof picked !== "string") return;
      const root = await invoke<string>("pak_root_from_launcher", { launcher: picked });
      const activePath = await invoke<string>("pak_active_path", { gameRoot: root });
      onPakRootChange(root);
      setPakRootSelectionError("");
      if (await invoke<boolean>("pak_has_unmanaged_pak", { active: activePath })) await runPakSetup(activePath);
    } catch (error) {
      setPakRootSelectionError(`无法识别游戏根目录：${String(error)}`);
    }
  }
  async function chooseAuroraLauncher() {
    try {
      const picked = await open({ multiple: false, filters: [{ name: "程序", extensions: ["exe"] }] });
      if (typeof picked !== "string") return;
      const filename = picked.split(/[\\/]/).pop() || "";
      if (!filename.toLowerCase().endsWith(".exe")) {
        setAuroraError("请选择 .exe 程序文件");
        return;
      }
      if (filename.toLowerCase() !== "aurora.exe") {
        const accepted = await confirm(`所选文件“${filename}”不是 Aurora.exe，可能不是 Aurora Launcher。是否仍要使用此文件？`, {
          title: "确认启动器路径",
          kind: "warning",
          okLabel: "仍然使用",
          cancelLabel: "取消",
        });
        if (!accepted) return;
      }
      localStorage.setItem("emm.neverness.aurora_launcher", picked);
      setAuroraPath(picked);
      setAuroraError("");
    } catch (error) { setAuroraError(`保存 Aurora Launcher 路径失败：${String(error)}`); }
  }

  // 启动设置编辑值（复刻 QAQM：附加启动参数）
  const [launchArgs, setLaunchArgs] = useState("");
  useEffect(() => {
    setLaunchArgs(launchConfig?.launch_args ?? "");
  }, [launchConfig]);

  async function pickLaunchExe(kind: "game" | "launcher" | "giml") {
    const picked = await open({
      multiple: false,
      filters: [{ name: "程序", extensions: ["exe", "cmd", "bat"] }],
    });
    if (typeof picked !== "string") return;
    if (kind === "game") {
      onSaveLaunchConfig({ game_path: picked });
    } else if (kind === "giml") {
      onSaveLaunchConfig({ giml_path: picked });
    } else {
      onSaveLaunchConfig({ launcher_path: picked });
    }
  }

  return (
    <div className="view">
      <div className="view-header">
        <div>
          <h2>系统设置</h2>
          <div className="subtitle">当前游戏与下载配置</div>
        </div>
      </div>

      {pakProgress && <div className="modal-overlay" role="dialog" aria-modal="true" aria-label="异环 Mod 迁移">
        <div className="modal">
          <div className="modal-head"><h3>{pakProgress.result ? "迁移结果" : "正在迁移 Mod"}</h3></div>
          <div className="exit-body" style={{ padding: "20px", whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: "50vh", overflowY: "auto" }}>
            {pakProgress.result ? <p>{pakProgress.result}</p> : <><p>已处理 {pakProgress.done} / {pakProgress.total} 项</p><progress max={Math.max(1, pakProgress.total)} value={pakProgress.done} style={{ width: "100%" }} /><p>当前：{pakProgress.current}</p><p>请勿关闭管理器或移动 Mod 文件。进度按 Mod 数量计算。</p></>}
          </div>
          {pakProgress.result && <div className="modal-foot"><div className="modal-actions"><button className="primary" onClick={() => setPakProgress(null)}>确定</button></div></div>}
        </div>
      </div>}
      <div className="settings-section">
        <h3 className="settings-section-title">当前游戏：{activeGameName}</h3>
        <div className="persist-card">
          {!isPak && <div className="persist-row download-dir-row">
            <span className="download-dir-label">
              Mods 文件夹：
              <strong className="download-dir-path" title={activeModsPath}>
                {activeModsPath || "（尚未设置）"}
              </strong>
            </span>
            <button className="panel-btn" onClick={onChangeModsPath}>
              📁 更改文件夹
            </button>
          </div>}
          {!isPak && <div className="persist-row download-dir-row">
            <span className="download-dir-label">
              游戏程序路径：
              <strong className="download-dir-path" title={launchConfig?.game_path}>
                {launchConfig?.game_path || "（未设置，原版启动不可用）"}
              </strong>
            </span>
            <button className="panel-btn" onClick={() => pickLaunchExe("game")}>
              📁 选择
            </button>
          </div>}
          {activeGameId === "neverness" && <>
            <div className="persist-row download-dir-row"><span className="download-dir-label">游戏根目录：<strong className="download-dir-path" title={pakRoot}>{pakRoot || "（尚未设置）"}</strong></span><button className="panel-btn" onClick={() => void choosePakLauncher()}>📁 选择</button></div>
            <div className="persist-row download-dir-row"><span className="download-dir-label">生效目录（自动推算）：<strong className="download-dir-path" title={pakActive}>{pakActive || "（请先选择游戏根目录）"}</strong></span></div>
            <div className="persist-row download-dir-row"><span className="download-dir-label">Mod 仓库：<strong className="download-dir-path" title={pakDisabled}>{pakDisabled || "（尚未设置）"}</strong></span><button className="panel-btn" disabled={!pakActive || pakMigrationBusy} onClick={() => void runPakSetup(pakActive, "setup")}>设置仓库</button><button className="panel-btn" disabled={!pakActive || !pakDisabled || pakMigrationBusy} onClick={() => void runPakSetup(pakActive, "check")}>检查迁移</button></div>
            {pakMigrationMessage && <p role="status" style={{ whiteSpace: "pre-wrap" }}>{pakMigrationMessage}</p>}
            <div className="persist-desc pak-path-hints">
              <div>游戏根目录：请选择异环游戏启动程序（名称包含 Launcher 的 exe 文件，非 Aurora）；程序会向上查找 Neverness To Everness 文件夹并自动识别根目录。不同服务器的启动程序可能位于不同层级。</div>
              <div>生效目录：无需填写，根据游戏根目录自动推算；目录不存在时不会自动创建。</div>
              <div>Mod 仓库：请选择已存在的独立文件夹，不能与生效目录相同或互相包含。启停通过目录联接完成，Mod 文件保留在仓库中；旧目录经确认后可迁移。</div>
              <div>启动方式：修改游戏根目录不会改变启动设置，请单独配置 Aurora Launcher。</div>
            </div>
            {pakRootSelectionError && <p role="alert">{pakRootSelectionError}</p>}
            {pakPathError && <p role="alert">{pakPathError}</p>}
          </>}
          {isPak && activeGameId !== "neverness" && <>
            <div className="persist-row download-dir-row"><span className="download-dir-label">游戏名称：<strong className="download-dir-path" title={activeGameName}>{activeGameName}</strong></span></div>
            <div className="persist-row download-dir-row"><span className="download-dir-label">Mod 仓库：<strong className="download-dir-path" title={pakDisabled}>{pakDisabled || "（尚未设置）"}</strong></span><button className="panel-btn" onClick={onChangePakRepo}>📁 更改</button></div>
            <div className="persist-row download-dir-row"><span className="download-dir-label">Mod 生效目录：<strong className="download-dir-path" title={pakActive}>{pakActive || "（尚未选择）"}</strong></span><button className="panel-btn" onClick={onSelectPakActiveDir}>{pakActive ? "📁 更改" : "📁 选择"}</button></div>
            {pakPathError && <p role="alert">{pakPathError}</p>}
            <div className="persist-desc pak-path-hints">
              <div>Mod 仓库：存放全部 Mod 实体的独立文件夹（每个角色一个子文件夹，每个 Mod 一个文件夹）。</div>
              <div>Mod 生效目录：游戏实际读取 PAK Mod 的目录，不同游戏位置不同，请自行选择已存在的文件夹。启用/停用时，程序会在该目录下创建或移除指向仓库的 Windows 目录联接。</div>
              <div>Mod 仓库与生效目录必须互不包含；新旧生效目录也不能互相包含。更改生效目录时，旧目录中指向仓库的联接会自动迁移到新目录；更改仓库时，生效目录中的联接会自动重连到新仓库中相同相对路径的 Mod（不移动 Mod 文件本身）。</div>
            </div>
          </>}
          {!isPak && <p className="persist-desc">
            以上两项<strong>跟随当前游戏切换</strong>，换游戏后会自动显示对应游戏的配置。
            Mods 文件夹请选择该游戏目录下的 <strong>Mods</strong> 文件夹，例如{" "}
            <code>XXMI MODS\EndField Game\Mods</code>；游戏程序路径留空时会自动从 XXMI Launcher 配置推断。
          </p>}
        </div>
      </div>

      {activeGameId === "endfield" && effState && (
        <div className="settings-section">
          <h3 className="settings-section-title">EFF 模组（明日方舟终末地）</h3>
          <div className="persist-card">
            <div className="persist-row download-dir-row">
              <span className="download-dir-label">EFF Mod 仓库：<strong className="download-dir-path" title={effState.repo}>{effState.repo || "（尚未设置）"}</strong></span>
              <button className="panel-btn" onClick={onEffSetRepo}>{effState.repo ? "📁 更改仓库" : "📁 设置仓库"}</button>
            </div>
            <div className="persist-row download-dir-row">
              <span className="download-dir-label">
                EFF 生效目录：
                <strong className="download-dir-path" title={effState.active}>
                  {effState.active || "（未检测到，请手动指定）"}{effState.active && effState.active_auto ? "（自动推断）" : ""}
                </strong>
              </span>
              <button className="panel-btn" onClick={onEffChooseActive}>📁 选择</button>
            </div>
            <div className="persist-row download-dir-row">
              <span className="download-dir-label">
                目录联接功能：
                <strong>{effState.junction_enabled ? "已开启（allow_mod_junctions=true）" : "已关闭（allow_mod_junctions=false）"}</strong>
              </span>
              <label
                className="eff-junction-switch"
                title={
                  effState.eff_ini
                    ? `开关会写入 ${effState.eff_ini} 中的 allow_mod_junctions（修改前自动备份为 eff.ini.emm-backup；游戏内按 F10 或重启生效）`
                    : "未找到 EFF 配置文件 plugin\\eff.ini，请先设置 EFF 生效目录"
                }
              >
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="EFF 目录联接功能"
                  checked={effState.junction_enabled}
                  disabled={!effState.eff_ini || effJunctionBusy}
                  onChange={(e) => onEffToggleJunctions(e.target.checked)}
                />
                <span className="eff-junction-slider" />
              </label>
            </div>
            <div className="persist-row download-dir-row">
              <span className="download-dir-label">
                EFF 版本：
                <strong>{effState.eff_version ? `v${effState.eff_version}` : "未检测到"}</strong>
                {effLatest?.hasUpdate && `（最新 v${effLatest.latestVersion}，可更新）`}
              </span>
              {effLatest?.hasUpdate && (
                <button
                  className="panel-btn"
                  onClick={onEffApplyUpdate}
                  disabled={effUpdating}
                  title="自动下载并替换 EFF 加载器组件（保留 eff.ini 与 Mods）"
                >
                  {effUpdating ? "⏳ 更新中…" : "⬆ 一键更新"}
                </button>
              )}
            </div>
            {effState.unmanaged.length > 0 && (
              <div className="persist-row download-dir-row">
                <span className="download-dir-label">
                  待迁移实体 Mod（{effState.unmanaged.length}）：
                  <strong className="download-dir-path" title={effState.unmanaged.join("\n")}>{effState.unmanaged.join("、")}</strong>
                </span>
                <button className="panel-btn" onClick={onEffMigrate}>迁移并换成联接</button>
              </div>
            )}
            <p className="persist-desc">
              EFF 仓库要求：已存在的独立普通文件夹，不能与生效目录互相包含，也不能放在游戏目录内。启用/停用通过目录联接完成，Mod 实体保留在仓库中；角色缩略图复用 XXMI 同名角色的封面。启用/停用后在游戏内按 <strong>F10</strong> 或重启游戏生效。
            </p>
            <p className="persist-desc">
              「目录联接功能」右侧开关直接改写 <code>plugin\eff.ini</code> 的 <code>allow_mod_junctions</code>（修改前自动备份），用于 EFF 更新重置配置后手动兜底；关闭只改配置开关，不会删除现有联接与 Mod 文件。
            </p>
            {effState.unmanaged.length > 0 && (
              <p className="persist-desc">
                迁移方式二选一：<strong>自动迁移</strong>（点击上方「迁移并换成联接」，建议先备份）会移动 Mod 并在原位置建立目录联接；也可以<strong>手动迁移</strong>——自行把实体 Mod 文件夹移动到仓库的对应角色目录，之后在角色一览里逐个启用（启用时自动建立联接）。
              </p>
            )}
          </div>
        </div>
      )}

      {!isPak && <div className="settings-section">
        <h3 className="settings-section-title">启动设置：{activeGameName}</h3>
        <div className="persist-card">
          {(launchConfig?.supported_modes ?? []).includes("GIML") && (
            <div className="persist-row download-dir-row">
              <span className="download-dir-label">
                GIML.exe 路径：
                <strong className="download-dir-path" title={launchConfig?.giml_path}>
                  {launchConfig?.giml_path || "（未设置，自动在桌面 / 下载目录里找）"}
                </strong>
              </span>
              <button className="panel-btn" onClick={() => pickLaunchExe("giml")}>
                📁 选择
              </button>
            </div>
          )}
          <div className="persist-row download-dir-row">
            <span className="download-dir-label">
              附加启动参数：
              <input
                className="launch-args-input"
                value={launchArgs}
                placeholder="例如 -dx11"
                onChange={(e) => setLaunchArgs(e.target.value)}
                onBlur={() => onSaveLaunchConfig({ launch_args: launchArgs })}
                onKeyDown={(e) => {
                  if (e.key === "Enter") onSaveLaunchConfig({ launch_args: launchArgs });
                }}
              />
            </span>
          </div>
          <p className="persist-desc">
            游戏 exe 路径留空时会自动从 XXMI Launcher 配置推断。
            <strong>EFMI / XXMI</strong> 等注入模式通过下面配置的 XXMI Launcher 带{" "}
            <code>--nogui --xxmi</code> 参数启动；<strong>原版启动</strong>直接运行游戏程序。
            <strong>GIML</strong>（原神）直接运行 GIML.exe 加壳启动器，路径留空时自动在桌面 / 下载目录的 GIML
            文件夹里查找。模式在左侧栏底部切换。
          </p>
        </div>
      </div>}

      {activeGameId === "neverness" ? <div className="settings-section">
        <h3 className="settings-section-title">Aurora Launcher</h3>
        <div className="persist-card">
          <div className="persist-row download-dir-row">
            <span className="download-dir-label">Aurora Launcher 路径：<strong className="download-dir-path" title={auroraPath}>{auroraPath || "（尚未设置）"}</strong></span>
            <button className="panel-btn" onClick={() => void chooseAuroraLauncher()}>📁 选择</button>
          </div>
          <p className="persist-desc">该路径单独保存，仅用于异环，不影响其他游戏的 XXMI 设置；左侧按钮用于启动 Aurora，游戏由 Aurora 启动。</p>
          <p className="persist-desc"><a className="aurora-download-link" href="https://gamebanana.com/tools/22803" onClick={(event) => { event.preventDefault(); void openUrl("https://gamebanana.com/tools/22803").catch((error) => setAuroraError(`打开下载页面失败：${String(error)}`)); }}>下载 Aurora Launcher</a></p>
          {auroraError && <p role="alert">{auroraError}</p>}
        </div>
      </div> : isPak ? <div className="settings-section">
        <h3 className="settings-section-title">Mod 启动器（可选）</h3>
        <div className="persist-card">
          <div className="persist-row download-dir-row">
            <span className="download-dir-label">启动程序：<strong className="download-dir-path" title={activeGame?.pak_launcher || ""}>{activeGame?.pak_launcher || "（未设置，左侧栏不显示启动按钮）"}</strong></span>
            <button className="panel-btn" onClick={onSelectPakLauncher}>📁 选择</button>
            {activeGame?.pak_launcher && <button className="panel-btn" onClick={onClearPakLauncher}>清除</button>}
          </div>
          <p className="persist-desc">自定义 PAK 游戏的启动功能默认不启用。选择启动程序后，左侧栏会显示启动按钮；管理器只负责启动你选择的程序，不对程序类型作限制（可选 exe / bat / cmd / lnk）。</p>
        </div>
      </div> : <div className="settings-section">
        <h3 className="settings-section-title">XXMI Launcher（全局）</h3>
        <div className="persist-card">
          <div className="persist-row download-dir-row">
            <span className="download-dir-label">
              XXMI 启动器路径：
              <strong className="download-dir-path" title={xxmiPath}>
                {xxmiPath || "（未设置，注入模式不可用）"}
              </strong>
            </span>
            <button className="panel-btn" onClick={onChangeXxmiPath}>
              📁 选择
            </button>
          </div>
          <p className="persist-desc">
            这是<strong>全局设置，配置一次所有游戏共用</strong>，切换游戏时不会变化。
            留空时会自动从 XXMI Launcher 的默认安装位置推断。
          </p>
        </div>
      </div>}

      <div className="settings-section">
        <h3 className="settings-section-title">下载</h3>
        <div className="persist-card">
          <div className="persist-row download-dir-row">
            <span className="download-dir-label">
              仅下载保存文件夹：
              <strong className="download-dir-path" title={downloadDir}>
                {downloadDir || "（系统默认下载文件夹）"}
              </strong>
            </span>
            <button className="panel-btn" onClick={onChangeDownloadDir}>
              📁 更改文件夹
            </button>
          </div>
          <p className="persist-desc">
            市场详情里「仅下载」的保存位置。默认为当前系统的下载文件夹，更改后立即生效。
          </p>
        </div>
      </div>

      {!isPak && <div className="settings-section">
        <h3 className="settings-section-title">Persist Bridge 已暂时移除</h3>
        <div className="persist-card">
          <p className="persist-desc" role="alert">
            由于原有功能架构过于老旧，可能与部分 Mod 产生严重冲突，缓存功能已暂时移除，未来将以更安全的方式重构。
            已有桥接文件、缓存、备份和被改写的 Mod INI 不会自动删除或还原；部分旧 Mod 仍可能依赖这些文件。
          </p>
        </div>
      </div>}

      <OverlayHotkeyCard />
    </div>
  );
}

// ===== 悬浮窗全局快捷键设置（独立小组件，自带状态与按键捕获） =====
function OverlayHotkeyCard() {
  const [hotkey, setHotkey] = useState("");
  const [capturing, setCapturing] = useState(false);
  const [preview, setPreview] = useState("");
  const [status, setStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    invoke<string>("get_overlay_hotkey")
      .then((v) => {
        if (!cancelled) {
          setHotkey(v);
          if (v === "未注册") {
            setStatus({ ok: false, text: "当前快捷键未注册（可能被其他程序占用或注册失败），请重新设置" });
          }
        }
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, []);

  useEffect(() => {
    if (!capturing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (e.key === "Escape") {
        setCapturing(false);
        setPreview("");
        return;
      }
      const mods: string[] = [];
      if (e.ctrlKey) mods.push("Ctrl");
      if (e.altKey) mods.push("Alt");
      if (e.shiftKey) mods.push("Shift");
      if (e.metaKey) mods.push("Win");
      const key = e.key;
      if (key === "Control" || key === "Alt" || key === "Shift" || key === "Meta") {
        setPreview(mods.join("+"));
        return;
      }
      let main = "";
      if (/^[a-zA-Z]$/.test(key)) main = key.toUpperCase();
      else if (/^[0-9]$/.test(key)) main = key;
      else if (/^F(?:[1-9]|1[0-2])$/.test(key)) main = key;
      else {
        setStatus({ ok: false, text: "主键仅支持字母、数字或 F1~F12" });
        setPreview("");
        return;
      }
      const combo = [...mods, main].join("+");
      setCapturing(false);
      setPreview("");
      setBusy(true);
      setStatus(null);
      // 先探测占用：占用时直接提示并保持原热键，不做注销/重注册
      invoke<boolean>("check_hotkey_available", { hotkey: combo })
        .then((available) => {
          if (!available) {
            setStatus({ ok: false, text: `「${combo}」已被其他程序占用，请换一个组合` });
            return;
          }
          return invoke<string>("set_overlay_hotkey", { hotkey: combo }).then((display) => {
            setHotkey(display);
            setStatus({ ok: true, text: `已生效：${display}` });
          });
        })
        .catch((err) => setStatus({ ok: false, text: String(err) }))
        .finally(() => {
          void getCurrentWebviewWindow().emitTo("overlay", "overlay-hotkey-changed")
            .catch((e) => console.warn("通知悬浮窗更新快捷键失败", e));
          setBusy(false);
        });
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [capturing]);

  return (
    <div className="settings-section">
      <h3 className="settings-section-title">悬浮窗</h3>
      <div className="persist-card">
        <div className="persist-row">
          <span>呼出 / 隐藏悬浮窗（被其他程序占用时请换一个组合）</span>
          <button
            className="panel-btn"
            disabled={busy}
            onClick={() => {
              setCapturing(true);
              setStatus(null);
              setPreview("");
            }}
          >
            {capturing
              ? preview
                ? `${preview}+…（按 Esc 取消）`
                : "请按下组合键…（Esc 取消）"
              : `⌨ ${hotkey || "Alt+F"}`}
          </button>
        </div>
        {status && <p className="persist-desc">{status.text}</p>}
        <p className="persist-desc">
          全局快捷键，游戏运行时也可呼出。切换 Mod 后是否立即生效取决于游戏及加载器的刷新机制。
          独占全屏的游戏可能无法显示悬浮窗，建议使用无边框 / 窗口化模式。
        </p>
      </div>
    </div>
  );
}

type PakEntry = { character: string; name: string; enabled: boolean; groups: number; error: string | null; /** 非阻断提示（文件组疑似不完整），仍允许启用 */ warning?: string | null; conflict: boolean; modified: number; cover: string };

function NevernessCharactersView({ gameId, skinsCatalog, cardSize, active, disabled, pathError, onSettings, dropped, onDropHandled, updateKeys, checkingUpdates, onCheckUpdates }: { gameId: string; skinsCatalog: Record<string, { characters: any[] }>; cardSize: number; active: string; disabled: string; pathError: string; onSettings: () => void; dropped: string[]; onDropHandled: () => void; updateKeys: string[]; checkingUpdates: boolean; onCheckUpdates: (force?: boolean) => void }) {
  // 异环（内置）与自定义 PAK 游戏共用本视图：默认角色初始化仅异环有，Mod 自定义排序按游戏隔离存储
  const isNevernessGame = gameId === "neverness";
  const orderKey = (name: string) => (isNevernessGame ? `emm.pak.order.${name}` : `emm.pak.order.${gameId}.${name}`);
  const [entries, setEntries] = useState<PakEntry[]>([]);
  const [selected, setSelected] = useState("");
  const [importSource, setImportSource] = useState("");
  const [importList, setImportList] = useState<ImportCandidate[]>([]);
  async function prepareImports(paths: string[], defaultCharacter: string) {
    // 同目录同名的 pak/ucas/utoc 组件文件合并为一个 Mod（后端会自动带上同名兄弟文件，优先以 .pak 作为入口）
    const modFiles = new Map<string, string>();
    for (const path of paths) {
      if (!/\.(pak|ucas|utoc)$/i.test(path)) continue;
      const parts = path.replace(/\\/g, "/").split("/");
      const file = parts.pop() || "";
      const stem = file.replace(/\.(pak|ucas|utoc)$/i, "").toLowerCase();
      const key = `${parts.join("/").toLowerCase()}|${stem}`;
      const existing = modFiles.get(key);
      if (!existing || /\.pak$/i.test(path)) modFiles.set(key, path);
    }
    const uniquePaths = paths.filter((p) => !/\.(pak|ucas|utoc)$/i.test(p)).concat([...modFiles.values()]);
    const items = await Promise.all(uniquePaths.map(async (path): Promise<ImportCandidate> => {
      const file = path.split(/[\\/]/).filter(Boolean).pop() || "";
      const isModFile = /\.(pak|ucas|utoc)$/i.test(path);
      const base = file.replace(/\.(zip|7z|rar)$/i, "").replace(/\.(pak|ucas|utoc)$/i, "");
      const name = isModFile ? base.replace(/_P$/i, "") : base;
      let character = defaultCharacter;
      if (!character) {
        try { character = await invoke<string>("pak_guess_character", { stem: name }) || ""; }
        catch { character = ""; }
      }
      return { path, name, character, size: 0 };
    }));
    if (items.length === 0) return;
    setImportList(items);
    setImportSource(uniquePaths[0]);
  }
  useEffect(() => {
    if (!dropped.length) return;
    void prepareImports(dropped, selected);
    onDropHandled();
  }, [dropped]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [modSearch, setModSearch] = useState("");
  const [selectedMod, setSelectedMod] = useState("");
  const [deletingPak, setDeletingPak] = useState<PakEntry | null>(null);
  const [pakNotes, setPakNotes] = useState<Record<string, string>>({});
  const [editingPakNote, setEditingPakNote] = useState(false);
  const [pakNoteDraft, setPakNoteDraft] = useState("");
  const [pakCoverBust, setPakCoverBust] = useState(0);
  const [pakHotkeys, setPakHotkeys] = useState<{ description: string; key: string }[] | null>(null);
  const [pakViewMode, setPakViewMode] = useState<"list" | "gallery">(() => localStorage.getItem("qaqm.viewMode") === "gallery" ? "gallery" : "list");
  const [pakSort, setPakSort] = useState<"name" | "status" | "time" | "custom">("name");
  const [pakSections, setPakSections] = useState<CharacterSection[]>([]);
  const [pakAssignments, setPakAssignments] = useState<Record<string, string>>({});
  const [pakSection, setPakSection] = useState("base");
  const [addingPakSection, setAddingPakSection] = useState(false);
  const [newPakSection, setNewPakSection] = useState("");
  const [pakOrder, setPakOrder] = useState<string[]>([]);
  useEffect(() => {
    if (!selected) return;
    let alive = true;
    setPakSection("base"); setSelectedMod("");
    Promise.all([invoke<CharacterSection[]>("list_sections", { character: selected }), invoke<Record<string, string>>("get_mod_sections"), invoke<Record<string, string>>("get_mod_notes")]).then(([sections, assignments, notes]) => { if (alive) { setPakSections(sections); setPakAssignments(assignments); setPakNotes(notes); } }).catch((e) => { if (alive) setError(String(e)); });
    try { const stored = JSON.parse(localStorage.getItem(orderKey(selected)) || "[]"); setPakOrder(Array.isArray(stored) ? stored.filter((x): x is string => typeof x === "string") : []); } catch { setPakOrder([]); }
    return () => { alive = false; };
  }, [selected, gameId]);
  const [characterFolders, setCharacterFolders] = useState<string[]>([]);
  const [characterCovers, setCharacterCovers] = useState<Record<string, string>>({});
  const revision = useRef(0);

  async function refresh(a = active, d = disabled) {
    const version = ++revision.current;
    if (!a || !d) { setEntries([]); setCharacterFolders([]); return; }
    try {
      const initKey = `emm.pak.defaults.v1.${a.toLocaleLowerCase()}|${d.toLocaleLowerCase()}`;
      let initWarning = "";
      if (isNevernessGame && localStorage.getItem(initKey) !== "done") {
        try {
          await invoke("pak_initialize_characters", { repo: d });
          localStorage.setItem(initKey, "done");
        } catch (error) { initWarning = `默认角色初始化失败，仍尝试读取仓库：${String(error)}`; }
      }
      const [result, folders, covers] = await Promise.all([
        invoke<PakEntry[]>("pak_scan", { repo: d, active: a }),
        invoke<string[]>("pak_list_characters", { repo: d }),
        invoke<Record<string, string>>("pak_character_covers", { repo: d }),
      ]);
      if (version === revision.current) { setEntries(result); setCharacterFolders(folders); setCharacterCovers(covers); setError(initWarning); }
    } catch (e) {
      if (version === revision.current) { setEntries([]); setCharacterFolders([]); setError(String(e)); }
    }
  }
  useEffect(() => { void refresh(); return () => { revision.current++; }; }, [active, disabled]);
  async function toggle(entry: PakEntry) {
    if (busy || entry.error || entry.conflict) return;
    setBusy(true); setError("");
    try {
      await invoke("pak_toggle", { repo: disabled, active, character: entry.character, name: entry.name, enable: !entry.enabled });
      setSelectedMod(`${entry.name}/${!entry.enabled}`);
      await refresh();
    } catch (e) { setError(String(e)); await refresh(); setError(String(e)); }
    finally { setBusy(false); }
  }
  async function savePakNote(entry: PakEntry) {
    if (busy) return;
    setBusy(true); setError("");
    try {
      await invoke("set_pak_mod_note", { repo: disabled, character: entry.character, modName: entry.name, note: pakNoteDraft });
      setPakNotes((prev) => ({ ...prev, [`${entry.character}/${entry.name}`]: pakNoteDraft }));
      setEditingPakNote(false);
    } catch (e) { setError(`保存备注失败：${String(e)}`); }
    finally { setBusy(false); }
  }
  async function deletePak() {
    if (!deletingPak || busy) return;
    const target = deletingPak;
    setBusy(true); setError("");
    try {
      await invoke("pak_delete", { repo: disabled, active, character: target.character, name: target.name });
      setDeletingPak(null);
      setSelectedMod("");
      await refresh();
    } catch (e) { setError(`移入回收站失败：${String(e)}`); }
    finally { setBusy(false); }
  }
  async function chooseImport(kind: "files" | "folder" = "files") {
    try {
      const source = kind === "folder"
        ? await open({ directory: true, multiple: false })
        : await open({
            multiple: true,
            filters: [{ name: "PAK Mod（压缩包或 .pak 文件）", extensions: ["zip", "7z", "rar", "pak"] }],
          });
      const picked = typeof source === "string" ? [source] : Array.isArray(source) ? source : [];
      if (picked.length === 0) return;
      await prepareImports(picked, selected);
    } catch (e) { setError(String(e)); }
  }
  async function importFolder(list: { path: string; character: string; name: string }[]) {
    const pending = list.filter((item) => item.character && item.name.trim());
    if (busy || !active || !disabled || pending.length === 0) {
      if (list.some((item) => !item.name.trim())) setError("Mod 名称不能为空");
      if (list.some((item) => !item.character)) setError("请为每个 Mod 选择角色");
      return;
    }
    setBusy(true); setError("");
    const failures: string[] = [];
    try {
      for (const item of pending) {
        try {
          await invoke("pak_import", { repo: disabled, active, source: item.path, character: item.character, name: item.name.trim() });
        } catch (e) {
          failures.push(`${item.name}：${String(e)}`);
        }
      }
      setImportSource(""); setImportList([]);
      // 先刷新再设置失败信息：refresh() 成功时会重置 error，放在前面才能把失败原因留给用户看到
      await refresh();
      if (failures.length > 0) setError(`部分导入失败：\n${failures.join("\n")}`);
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  const names = [...characterFolders].sort((a, b) => a.localeCompare(b, "zh-CN"));
  const pakGroups: CharacterGroup[] = names.map((name) => {
    const mods = entries.filter((entry) => entry.character === name).map((entry): ModEntry => ({ name: entry.name, character: name, folder_name: entry.name, enabled: entry.enabled, rel_path: `${name}/${entry.name}`, has_cover: false, cover: "", modified: 0 }));
    return { name, mods, cover: characterCovers[name] || "", enabled_count: mods.filter((mod) => mod.enabled).length, total_count: mods.length, pinyin: "", pinyin_initials: "" };
  });
  const officialPakSkins = findCharacterSkins(skinsCatalog, gameId, selected);
  const selectedEntries = entries.filter((e) => e.character === selected);
  const visibleEntries = selectedEntries.filter((e) => (pakAssignments[`${selected}/${e.name}`] || "base") === pakSection && e.name.toLowerCase().includes(modSearch.trim().toLowerCase())).sort((a, b) => {
    if (pakSort === "status") return Number(b.enabled) - Number(a.enabled) || a.name.localeCompare(b.name, "zh-CN");
    if (pakSort === "time") return b.modified - a.modified || a.name.localeCompare(b.name, "zh-CN");
    if (pakSort === "custom") { const rank = (name: string) => { const index = pakOrder.indexOf(name); return index < 0 ? pakOrder.length : index; }; return rank(a.name) - rank(b.name) || a.name.localeCompare(b.name, "zh-CN"); }
    return a.name.localeCompare(b.name, "zh-CN");
  });
  const detailEntry = selectedEntries.find((e) => `${e.name}/${e.enabled}` === selectedMod);
  useEffect(() => { setEditingPakNote(false); setPakNoteDraft(""); }, [selectedMod, selected]);
  useEffect(() => {
    setPakHotkeys(null);
    if (!detailEntry || detailEntry.conflict) return;
    let alive = true;
    invoke<{ description: string; key: string }[]>("pak_get_hotkeys", {
      repo: disabled, character: detailEntry.character, name: detailEntry.name,
    }).then((keys) => { if (alive) setPakHotkeys(keys); }).catch(() => { if (alive) setPakHotkeys([]); });
    return () => { alive = false; };
  }, [active, disabled, selected, selectedMod, detailEntry?.conflict, pakCoverBust]);
  async function savePakCover(entry: PakEntry, blob: Blob) {
    if (busy || entry.conflict) return;
    if (blob.size > 20 * 1024 * 1024) { setError("图片不能超过 20 MiB"); return; }
    setBusy(true); setError("");
    try {
      const bitmap = await createImageBitmap(blob);
      let png: Blob;
      try {
        const canvas = document.createElement("canvas");
        canvas.width = bitmap.width; canvas.height = bitmap.height;
        const context = canvas.getContext("2d");
        if (!context) throw new Error("无法处理图片");
        context.drawImage(bitmap, 0, 0);
        png = await new Promise<Blob>((resolve, reject) => canvas.toBlob((result) => result ? resolve(result) : reject(new Error("图片转换失败")), "image/png"));
      } finally { bitmap.close(); }
      if (png.size > 20 * 1024 * 1024) throw new Error("转换后的图片超过 20 MiB");
      await invoke("pak_save_cover", { repo: disabled, character: entry.character, name: entry.name, base64Data: arrayBufferToBase64(await png.arrayBuffer()) });
      setPakCoverBust(Date.now());
      await refresh();
    } catch (e) { setError(`保存预览图失败：${String(e)}`); }
    finally { setBusy(false); }
  }
  useEffect(() => {
    function onPaste(event: ClipboardEvent) {
      if (!detailEntry || editingPakNote) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, [contenteditable=true]")) return;
      const image = Array.from(event.clipboardData?.items || []).find((item) => item.type.startsWith("image/"))?.getAsFile();
      if (image) { event.preventDefault(); void savePakCover(detailEntry, image); }
    }
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [detailEntry, busy, editingPakNote, active, disabled]);
  if (selected) return <div className="detail-layout">
    <div className="detail-main">
      <div className="detail-header">
        <button className="back-btn" onClick={() => { setSelected(""); setModSearch(""); }} title="返回角色一览">←</button>
        <h2>{selected}</h2><span className="header-tag">原角色</span>
        <div className="detail-header-right"><button className="gallery-btn" onClick={() => { const next = pakViewMode === "list" ? "gallery" : "list"; setPakViewMode(next); localStorage.setItem("qaqm.viewMode", next); }}>{pakViewMode === "list" ? "🖼 进入画廊" : "☰ 进入列表"}</button><button className="panel-btn" onClick={() => void chooseImport("folder")} disabled={busy || !active || !disabled} title="选择已解压的 Mod 文件夹导入">📁 导入文件夹</button><button className="primary" onClick={() => void chooseImport("files")} disabled={busy || !active || !disabled}>＋ 导入 Mod</button></div>
      </div>
      <div className="sections-bar"><div className="sections-head"><span className="sections-title">外观分区</span><span className="sections-meta">{officialPakSkins.length} 款官方皮肤 · {1 + officialPakSkins.length + pakSections.length} 个分区</span><span className="sections-hint">切换仅筛选显示，不会自动启停</span></div><div className="sections-list">
        {[{ id: "base", name: "原角色" }, ...pakSections].map((section) => { const members = selectedEntries.filter((entry) => (pakAssignments[`${selected}/${entry.name}`] || "base") === section.id); return <div key={section.id} className={`section-card ${pakSection === section.id ? "active" : ""}`} onClick={() => setPakSection(section.id)}><div className="section-cover">{section.id === "base" ? <Cover basePath="" character={selected} cover="" gameId={gameId} /> : <span className="section-cover-placeholder">＋</span>}</div><div className="section-info"><div className="section-name">{section.name}</div><div className="section-en">{section.id === "base" ? "Original" : "自定义"}</div><div className="section-stat">{members.filter((entry) => entry.enabled).length} 启用 · {members.length} Mod</div></div>{section.id !== "base" && <button className="section-del" title="删除分区，Mod 归回原角色" onClick={(e) => { e.stopPropagation(); void invoke("delete_section", { id: section.id }).then(() => { setPakSections((prev) => prev.filter((s) => s.id !== section.id)); setPakAssignments((prev) => Object.fromEntries(Object.entries(prev).filter(([, id]) => id !== section.id))); setPakSection("base"); }).catch((err) => setError(String(err))); }}>✕</button>}</div>; })}
        {officialPakSkins.map((skin) => { const members = selectedEntries.filter((entry) => pakAssignments[`${selected}/${entry.name}`] === skin.sectionId); return <div key={skin.sectionId} className={`section-card ${pakSection === skin.sectionId ? "active" : ""}`} title={skin.nameEn || skin.nameZh} onClick={() => setPakSection(skin.sectionId)}><div className="section-cover">{skin.image ? <img src={skin.image} alt={skin.nameZh} className="cover-img" /> : <span className="section-cover-placeholder">皮</span>}</div><div className="section-info"><div className="section-name">{skin.nameZh}</div><div className="section-en">{skin.nameEn || "官方皮肤"}</div><div className="section-stat">{members.filter((entry) => entry.enabled).length} 启用 · {members.length} Mod</div></div></div>; })}
        {addingPakSection ? <div className="section-card adding"><input autoFocus value={newPakSection} maxLength={20} placeholder="分区名称" onChange={(e) => setNewPakSection(e.target.value)} onBlur={() => setAddingPakSection(false)} onKeyDown={(e) => { if (e.key === "Escape") setAddingPakSection(false); if (e.key === "Enter" && newPakSection.trim()) { const name = newPakSection.trim(); void invoke<CharacterSection>("add_section", { character: selected, name }).then((section) => { setPakSections((prev) => [...prev, section]); setPakSection(section.id); setNewPakSection(""); setAddingPakSection(false); }).catch((err) => setError(String(err))); } }} /></div> : <button className="section-card add-section" onClick={() => { setNewPakSection(""); setAddingPakSection(true); }}><span>＋</span><span>新增分区</span><span className="add-sub">名称自定义</span></button>}
      </div></div>
      <div className="detail-toolbar">
        <div className="search-box"><span className="search-icon">🔍</span><input value={modSearch} onChange={(e) => setModSearch(e.target.value)} placeholder="搜索 Mod 名称…" />{modSearch && <button className="search-clear" onClick={() => setModSearch("")}>✕</button>}</div>
        <div className="sort-group"><span className="sort-label">排序</span>{([['name', '名称'], ['status', '状态'], ['time', '时间'], ['custom', '自定义']] as const).map(([key, label]) => <button key={key} className={`sort-chip ${pakSort === key ? 'active' : ''}`} onClick={() => setPakSort(key)}>{label}</button>)}</div>
        <span className="mod-count-hint">{visibleEntries.length} / {selectedEntries.length}</span>
      </div>
      {error && !importSource && <p role="alert">{error}</p>}
      <div className="detail-mod-list">
        <div className={pakViewMode === "gallery" ? "gallery-grid" : undefined}>
        {visibleEntries.map((entry) => {
          const key = `${entry.name}/${entry.enabled}`;
          const moveOrder = (delta: number) => { const all = [...pakOrder.filter((name) => selectedEntries.some((item) => item.name === name)), ...selectedEntries.map((item) => item.name).filter((name) => !pakOrder.includes(name))]; const index = all.indexOf(entry.name); const next = index + delta; if (index < 0 || next < 0 || next >= all.length) return; [all[index], all[next]] = [all[next], all[index]]; try { localStorage.setItem(orderKey(selected), JSON.stringify(all)); setPakOrder(all); } catch (err) { setError(String(err)); } };
          const toggleControl = <label className="switch" onClick={(e) => e.stopPropagation()} title={entry.conflict ? "同名冲突" : entry.error || "通过目录映射启用或停用"}><input type="checkbox" checked={entry.enabled} disabled={busy || entry.conflict || !!entry.error} onChange={() => void toggle(entry)} /><span className="slider" /></label>;
          return pakViewMode === "gallery" ? <div className={`gallery-card ${entry.enabled ? "enabled" : "disabled"} ${key === selectedMod ? "selected" : ""}`} key={key} onClick={() => setSelectedMod(key)}><div className="gallery-cover">{entry.cover ? <Cover key={`${key}-${pakCoverBust}`} basePath={disabled} character={entry.character} cover={`${entry.name}/${entry.cover}`} bust={pakCoverBust} /> : <span className="gallery-cover-placeholder">🖼️</span>}</div><div className="gallery-card-bar"><span className="gallery-card-name">{entry.name}</span>{toggleControl}</div></div> : <div className={`detail-mod-row ${entry.enabled ? "on" : "off"} ${key === selectedMod ? "active" : ""}`} key={key} onClick={() => setSelectedMod(key)}>{toggleControl}<div className="row-info"><div className="row-name">{entry.name}</div><div className="row-sub">{entry.conflict ? "映射冲突，请检查生效目录" : entry.error ? `异常：${entry.error}` : <>{entry.enabled ? "已映射" : "未映射"} · {entry.groups} 组 PAK 文件{entry.warning && <span className="pak-warning" title={entry.warning}> · ⚠ {entry.warning}</span>}</>}</div></div>{pakSort === "custom" && <span onClick={(e) => e.stopPropagation()}><button onClick={() => moveOrder(-1)} title="上移">↑</button><button onClick={() => moveOrder(1)} title="下移">↓</button></span>}<button className="row-delete" disabled={busy || entry.conflict} title={entry.conflict ? "请先处理同名冲突" : "删除此 Mod（移入回收站）"} onClick={(e) => { e.stopPropagation(); setError(""); setDeletingPak(entry); }}>✕</button></div>;
        })}
        </div>
        {visibleEntries.length === 0 && <div className="empty-hint">{modSearch ? `没有匹配「${modSearch}」的 Mod` : "该角色下暂无 Mod"}</div>}
        <div className="detail-drop-hint"><span className="drop-icon">📁</span><span>点击右上角「导入 Mod」或拖入压缩包、Mod 文件夹或 .pak 文件</span></div>
      </div>
    </div>
    <div className="detail-panel">{detailEntry ? <><div className="detail-preview" title={detailEntry.cover ? "双击在悬浮图片窗查看原图" : undefined} onDoubleClick={(e) => { if (!detailEntry.cover) return; e.preventDefault(); void invoke("pak_open_image", { repo: disabled, character: detailEntry.character, name: detailEntry.name, cover: detailEntry.cover, title: detailEntry.name }).catch((err) => setError(`打开图片失败：${String(err)}`)); }}>{detailEntry.cover ? <Cover key={`${selectedMod}-${pakCoverBust}`} basePath={disabled} character={detailEntry.character} cover={`${detailEntry.name}/${detailEntry.cover}`} bust={pakCoverBust} /> : <span className="preview-placeholder">选择图片 / Ctrl+V 粘贴设置预览图</span>}<div className="preview-overlay"><span>{detailEntry.cover ? "点击“选择图片”或 Ctrl+V 粘贴替换 · 双击悬浮看原图" : "点击“选择图片”或 Ctrl+V 粘贴"}</span></div></div><div className="detail-title-row"><h3 className="detail-title">{detailEntry.name}</h3><label className="panel-btn">选择图片<input type="file" accept="image/png,image/jpeg,image/webp" hidden onChange={(e) => { const file = e.target.files?.[0]; if (file) void savePakCover(detailEntry, file); e.target.value = ""; }} /></label></div><div className="panel-box"><div className="panel-box-row"><div className="panel-box-head"><span className="panel-box-title">外观分区</span><span className="panel-box-hint">仅用于整理，不改变启用状态</span></div><select className="panel-select" value={pakAssignments[`${selected}/${detailEntry.name}`] || "base"} onChange={(e) => { const sectionId = e.target.value; const key = `${selected}/${detailEntry.name}`; void invoke("set_mod_section", { character: selected, modName: detailEntry.name, sectionId }).then(() => setPakAssignments((prev) => ({ ...prev, [key]: sectionId }))).catch((err) => setError(String(err))); }}><option value="base">原角色</option>{officialPakSkins.map((skin) => <option key={skin.sectionId} value={skin.sectionId}>{skin.nameZh}</option>)}{pakSections.map((section) => <option key={section.id} value={section.id}>{section.name}</option>)}</select></div></div><div className="detail-status"><span className={`status-dot ${detailEntry.enabled ? "on" : "off"}`} />{detailEntry.enabled ? "已映射" : "未映射"}</div><div className="panel-box note-box"><div className="panel-box-row"><div className="panel-box-head"><span className="panel-box-title">📝 备注</span><button className="panel-link-btn" disabled={busy || detailEntry.conflict} onClick={() => { setPakNoteDraft(pakNotes[`${selected}/${detailEntry.name}`] || ""); setEditingPakNote(true); }}>{pakNotes[`${selected}/${detailEntry.name}`] ? "编辑" : "添加"}</button></div>{editingPakNote ? <div className="note-editor"><textarea className="note-textarea" autoFocus placeholder="点击添加备注..." value={pakNoteDraft} onChange={(e) => setPakNoteDraft(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) void savePakNote(detailEntry); }} /><div className="note-editor-actions"><button className="panel-link-btn" disabled={busy} onClick={() => void savePakNote(detailEntry)}>保存</button><button className="panel-link-btn dim" disabled={busy} onClick={() => setEditingPakNote(false)}>取消</button></div></div> : <div className={`note-text ${pakNotes[`${selected}/${detailEntry.name}`] ? "" : "note-empty"}`} onClick={() => { if (!busy && !detailEntry.conflict) { setPakNoteDraft(pakNotes[`${selected}/${detailEntry.name}`] || ""); setEditingPakNote(true); } }}>{pakNotes[`${selected}/${detailEntry.name}`] || "点击添加备注..."}</div>}</div></div><div className="panel-box hk-box"><div className="panel-box-row"><div className="panel-box-head"><span className="panel-box-title">⌨ 切换按键</span><button className="panel-icon-btn" title="重新检测按键" onClick={() => setPakCoverBust(Date.now())}>🔄</button></div><div className="hk-list">{detailEntry.conflict ? <div className="hk-empty">请先处理同名冲突</div> : pakHotkeys === null ? <div className="hk-empty">检测中…</div> : pakHotkeys.length ? pakHotkeys.map((hk) => <div className="hk-row" key={`${hk.description}/${hk.key}`}><span className="hk-name">{hk.description}</span><span className="hk-right"><span className="keycap">{hk.key}</span></span></div>) : <div className="hk-empty">未检测到切换按键</div>}</div></div></div><button className="panel-btn" disabled={busy || detailEntry.conflict} onClick={() => { setError(""); void invoke("pak_open_folder", { repo: disabled, character: detailEntry.character, name: detailEntry.name }).catch((err) => setError(`打开文件夹失败：${String(err)}`)); }}>📁 打开 Mod 文件夹</button><button className="panel-btn delete" disabled={busy || detailEntry.conflict} onClick={() => { setError(""); setDeletingPak(detailEntry); }}>🗑 删除</button></> : <div className="empty-hint">选择一个 Mod 查看详情</div>}</div>
    {deletingPak && <div className="modal-overlay" onClick={() => { if (!busy) setDeletingPak(null); }}><div className="confirm-modal" onClick={(e) => e.stopPropagation()}><div className="confirm-icon">⚠️</div><h3 className="confirm-title">确认删除</h3><p className="confirm-text">将「{deletingPak.name}」整个文件夹移入回收站？</p><p className="confirm-text">位置：{disabled}\\{deletingPak.character}\\{deletingPak.name}</p><p className="hint">包含文件夹内所有文件。回收站不可用或空间不足时操作可能失败；不会改为永久删除。</p>{error && <p role="alert">{error}</p>}<div className="confirm-actions"><button className="confirm-primary" disabled={busy} onClick={() => void deletePak()}>{busy ? "处理中…" : "移入回收站"}</button><button className="confirm-cancel" disabled={busy} onClick={() => setDeletingPak(null)}>取消</button></div></div></div>}
    {importSource && <ImportDialog key={importSource} items={importList} characters={names} busy={busy} pakMode error={error} onCancel={() => { if (!busy) { setImportSource(""); setImportList([]); setError(""); } }} onConfirm={(list) => void importFolder(list)} />}
  </div>;
  return <><CharactersView groups={pakGroups} gameId={gameId} skinsCatalog={skinsCatalog} modsPath={disabled} selectedChar="" onSelect={setSelected} onRename={(oldName, newName) => { void (async () => {
    if (names.some((name) => name.toLocaleLowerCase() === newName.toLocaleLowerCase())) { setError("角色名称已存在"); return; }
    try {
      await invoke("pak_rename_character", { repo: disabled, active, oldName, newName });
      const oldOrder = localStorage.getItem(orderKey(oldName));
      if (oldOrder && !localStorage.getItem(orderKey(newName))) localStorage.setItem(orderKey(newName), oldOrder);
      await refresh();
    } catch (e) { setError(`角色重命名失败：${String(e)}`); }
  })(); }} onAddCharacter={(name) => {
    if (!name.trim() || names.some((existing) => existing.toLocaleLowerCase() === name.toLocaleLowerCase())) { setError("角色名称为空或已存在"); return; }
    void invoke("pak_add_character", { repo: disabled, name: name.trim() })
      .then(() => refresh())
      .catch((e) => setError(`创建角色失败：${String(e)}`));
  }} onPickArchives={() => void chooseImport("files")} onPickFolder={() => void chooseImport("folder")} onOpenPack={() => {}} onRefreshAll={() => void refresh()} cardSize={cardSize} updateKeys={updateKeys} checkingUpdates={checkingUpdates} onCheckUpdates={onCheckUpdates} pakMode />
  {(!active || !disabled || pathError) && <p className="hint">{pathError || "请先在系统设置中配置游戏根目录和Mod 仓库。"} <button onClick={onSettings}>去系统设置</button></p>}
  {error && !importSource && <p role="alert">{error}</p>}
  {importSource && <ImportDialog key={importSource} items={importList} characters={names} busy={busy} pakMode error={error} onCancel={() => { if (!busy) { setImportSource(""); setImportList([]); setError(""); } }} onConfirm={(list) => void importFolder(list)} />}
  </>;
  /* 旧异环一览已由 CharactersView 替代。
    <div className="char-header-panel">
      <div className="char-header-top">
        <div><h2>{selected ? `${selected} · Mod 管理` : "角色列表"}</h2>
          <div className="subtitle">当前显示 {visible.length} / {names.length} 个角色，合计 {entries.length} 个 Mod</div>
        </div>
        <div className="char-header-actions">
          {selected && <button className="panel-btn" onClick={() => setSelected("")}>返回角色一览</button>}
          <button className="panel-btn" disabled={busy || !active || !disabled} onClick={() => void chooseImport()} title="导入已解压的 PAK Mod 文件夹">📦 导入文件夹</button>
          <button className="panel-btn" disabled title="异环整合包导入尚未接入">🧩 整合包导入</button>
          <button className="panel-btn repair" disabled title="开发中，敬请期待">🛠 修复 Mod</button>
          <button className="panel-btn" disabled={busy || !active || !disabled} onClick={() => void refresh()}>刷新 / 整理</button>
        </div>
      </div>
      {!selected && <div className="char-toolbar">
        <div className="search-box char-search"><span className="search-icon">🔍</span><input placeholder="搜索角色名..." value={search} onChange={(e) => setSearch(e.target.value)} />{search && <button className="search-clear" onClick={() => setSearch("")}>✕</button>}</div>
        <div className="filter-group"><span className="group-label">显示</span>{([["hasMods", "有内容"], ["all", "全部角色"], ["hasEnabled", "启用中"]] as const).map(([key, label]) => <button key={key} className={`sort-chip ${filter === key ? "active" : ""}`} onClick={() => { setFilter(key); localStorage.setItem("qaqm.characterFilter", key); }}>{label}</button>)}<button className="sort-chip" disabled title="异环更新检测尚未接入">有更新</button></div>
        <div className="filter-group"><span className="group-label">排序</span>{([["recent", "常用"], ["mods", "Mod 数量"], ["name", "名称"]] as const).map(([key, label]) => <button key={key} className={`sort-chip ${sortBy === key ? "active" : ""}`} onClick={() => { setSortBy(key); localStorage.setItem("qaqm.characterSort", key); }}>{label}</button>)}<button className="sort-chip" disabled title="异环自定义排序尚未接入">自定义</button></div>
      </div>}
      {(!active || !disabled || pathError) && <p className="hint">{pathError || "请先在系统设置中配置游戏根目录和Mod 仓库。"} <button onClick={onSettings}>去系统设置</button></p>}
      {error && <p role="alert">{error}</p>}
      {importSource && <ImportDialog key={importSource} items={importList} characters={names} busy={busy} pakMode error={error} onCancel={() => { if (!busy) { setImportSource(""); setImportList([]); setError(""); } }} onConfirm={(list) => void importFolder(list)} />}
    </div>
    {!selected ? <>
      <div className="char-grid" style={{ "--card-w": `${cardSize}px` } as React.CSSProperties}>
        <div className="char-card char-card-add" title="异环新增角色尚未接入" aria-disabled="true"><span className="add-char-plus">＋</span><span className="add-char-label">新增角色（暂不可用）</span></div>
        {visible.map((name) => { const mods = entries.filter((e) => e.character === name); return <div className="char-card" key={name} onClick={() => setSelected(name)}>
          <div className="char-cover"><Cover basePath="" character={name} cover="" gameId="neverness" /><span className="cover-badge mod">{mods.filter((m) => m.enabled).length}/{mods.length}</span></div>
          <div className="char-card-name"><span className="name-text">{name}</span></div>
        </div>; })}
      </div>
    </> : <div className="panel-box">
      {selectedEntries.length === 0 && <p className="hint">此角色暂无 Mod，可选择导入已解压的 Mod 文件夹。</p>}
      {selectedEntries.map((entry) => <div className="persist-row" key={`${entry.character}/${entry.name}/${entry.enabled}`}>
        <span>{entry.name} · {entry.enabled ? "生效目录" : "Mod 仓库"}{entry.conflict ? " · 同名冲突" : entry.error ? ` · 异常：${entry.error}` : ` · ${entry.groups} 组${entry.warning ? ` · ⚠ ${entry.warning}` : ""}`}</span>
        <button disabled={busy || entry.conflict || !!entry.error} onClick={() => void toggle(entry)}>{entry.enabled ? "停用" : "启用"}</button>
      </div>)}
    </div>}
  </div>; */
}

// ===== 封面图组件（使用 asset 协议，避免 base64 撑爆 DOM） =====
function Cover({
  basePath,
  character,
  cover,
  bust,
  gameId,
}: {
  basePath: string;
  character: string;
  cover: string;
  /** 变更戳：改变时强制重新加载图片（绕过缓存） */
  bust?: number;
  /** 游戏 id：用于回退到打包进程序的内置封面 */
  gameId?: string;
}) {
  // 本地封面（用户自定义/目录自带）加载失败后，依次回退：内置封面 → emoji
  const [stage, setStage] = useState<"local" | "builtin" | "emoji">("local");
  const fullPath = `${basePath}/${character}/${cover}`.replace(/\\/g, "/");
  const localSrc = convertFileSrc(fullPath) + (bust ? `?v=${bust}` : "");
  const hasBuiltin = !!gameId && (BUILTIN_COVERS[gameId] || []).includes(character);
  const builtinSrc = hasBuiltin
    ? `/character-covers/${encodeURIComponent(gameId!)}/${encodeURIComponent(character)}.webp`
    : "";

  if (stage === "emoji" || (!cover && !builtinSrc)) {
    return <div className="char-emoji">🎭</div>;
  }
  const src = stage === "local" && cover ? localSrc : builtinSrc;
  return (
    <img
      src={src}
      alt={character}
      className="cover-img"
      loading="lazy"
      draggable={false}
      onError={() => {
        if (stage === "local" && builtinSrc) setStage("builtin");
        else setStage("emoji");
      }}
    />
  );
}

/** ArrayBuffer → base64（分块，避免大图爆栈） */
function arrayBufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/** 从内置皮肤目录里查某个角色的官方皮肤 */
function findCharacterSkins(
  catalog: Record<string, { characters: any[] }>,
  gameId: string,
  charName: string
): OfficialSkin[] {
  const gameData = catalog?.[gameId];
  if (!gameData?.characters) return [];
  const norm = (s: string) =>
    String(s || "").trim().toLowerCase().replace(/\s+/g, "");
  const key = norm(charName);
  const found = gameData.characters.find((c: any) => {
    if (norm(c.nameZh) === key) return true;
    if (c.nameEn && norm(c.nameEn) === key) return true;
    return (c.aliases || []).some((a: string) => norm(a) === key);
  });
  return (found?.skins || []) as OfficialSkin[];
}

export default App;
