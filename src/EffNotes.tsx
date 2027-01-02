import { useEffect, useState } from "react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { openUrl } from "@tauri-apps/plugin-opener";
import "./EffNotes.css";

/** EFF 官方模组管理器（必装） */
const EFF_MANAGER_URL = "https://github.com/ssice-a/EFF-Mod-Manager";

/** 跟随管理器主题偏好（emm-theme-pref） */
function applyTheme() {
  const saved = localStorage.getItem("emm-theme-pref");
  const pref = saved === "dark" || saved === "light" || saved === "system" ? saved : "system";
  const dark = pref === "dark" || (pref === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}
applyTheme();

export default function EffNotes() {
  const [closeError, setCloseError] = useState("");
  const [noMore, setNoMore] = useState(() => {
    try { return localStorage.getItem("emm.eff.notes_dismiss_auto") === "1"; } catch { return false; }
  });

  // 勾选「不再自动提示」立即生效：写入后 App 不再因配置完成 / 切入终末地而自动弹出本窗口
  function toggleNoMore(next: boolean) {
    setNoMore(next);
    try {
      if (next) localStorage.setItem("emm.eff.notes_dismiss_auto", "1");
      else localStorage.removeItem("emm.eff.notes_dismiss_auto");
    } catch { /* ignore */ }
  }

  // 「知道了」关闭窗口（原生标题栏 × 也可以）
  function close() {
    void getCurrentWebviewWindow()
      .close()
      .catch((err) => {
        // 权限或 IPC 不可用时兜底尝试脚本关闭，并把失败显示出来而不是静默
        window.close();
        setCloseError(`关闭窗口失败：${String(err)}（可用标题栏 × 关闭）`);
      });
  }

  // Esc 关闭
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="eff-notes">
      <div className="eff-notes-head">
        <span className="eff-notes-logo">📖</span>
        <div>
          <h2>终末地 EFF 模组必看</h2>
          <p>使用 EFF 加载器前请先阅读以下内容</p>
        </div>
        <button className="eff-notes-close" onClick={close} title="关闭（Esc）">✕</button>
      </div>

      <div className="eff-notes-body">
        <div className="eff-notes-risk">
          ⚠️ <strong>使用 Mod 可能违反游戏规则，存在游戏账号被处罚或封禁的风险。</strong>
          请自行了解相关规则并谨慎使用。本管理器仅负责管理 Mod 文件：不注入游戏、不修改游戏本体、不替加载器工作。
        </div>

        <div className="eff-notes-tool">
          <div className="eff-notes-tool-head">
            <strong>📦 EFF 官方模组管理器</strong>
            <span className="eff-notes-tool-badge">必装</span>
          </div>
          <p>EFF 加载器的官方管理器，必装，用于更新 EFF 与管理兜底。</p>
          <button
            className="eff-notes-tool-btn"
            onClick={() => void openUrl(EFF_MANAGER_URL).catch((err) => setCloseError(`打开链接失败：${String(err)}`))}
            title={EFF_MANAGER_URL}
          >
            🔗 打开 GitHub 页面
          </button>
        </div>

        <section>
          <h3>EFF 是什么</h3>
          <p>
            EFF 是终末地的独立 Mod 加载器，Mod 存放在游戏目录的 <code>plugin\mods</code> 中，通过{" "}
            <code>mod.ini</code> 替换游戏资源（模型 / 贴图 / 动画等）。它与 XXMI 是两套互相独立的加载方式。
          </p>
        </section>

        <section>
          <h3>管理器如何管理 EFF Mod</h3>
          <ul>
            <li>
              Mod 实体统一存放在 <strong>EFF 仓库</strong>（按角色分文件夹），原始文件不会被移动进游戏目录；
            </li>
            <li>
              <strong>启用</strong>：在 <code>plugin\mods</code> 建立指向仓库 Mod 的 Windows <strong>目录联接</strong>；
              <strong>停用</strong>：移除该联接。启停几乎瞬时完成；
            </li>
            <li>
              删除联接、更换仓库等操作只处理管理器自己创建的联接，不会碰你的其它文件。
            </li>
          </ul>
        </section>

        <section>
          <h3>首次使用前的两件事</h3>
          <ul>
            <li>
              在「系统设置 → EFF 模组」设置 <strong>EFF Mod 仓库</strong>（已存在的独立普通文件夹，不能放在游戏目录内）；
            </li>
            <li>
              允许管理器写入 <code>plugin\eff.ini</code>，把 <code>allow_mod_junctions</code> 设为{" "}
              <code>true</code>（EFF 官方提供给外部管理器的开关，修改前会自动备份）。<strong>不开启此项 EFF 会忽略联接</strong>，Mod 不会生效。
            </li>
          </ul>
        </section>

        <section>
          <h3>启用 / 停用后如何生效</h3>
          <p>
            管理器只改联接，不替你操作游戏：<strong>在游戏内按 <code>F10</code> 重载，或重启游戏</strong>后生效。
          </p>
        </section>

        <section>
          <h3>游戏内的 EFF 面板</h3>
          <p>
            游戏内按 <code>Ins</code> 打开 EFF 自带面板。Mod 的参数开关与<strong>切换热键由作者写在 mod.ini 里</strong>，
            可在面板中查看；EFF Mod 自带的说明 / 热键图，可以在管理器里双击 Mod 缩略图放大查看原图。
          </p>
        </section>

        <section>
          <h3>与 XXMI 同时使用（重要）</h3>
          <p>
            <strong>同一角色同时启用 XXMI 与 EFF 的 Mod 可能导致游戏崩溃。</strong>
            管理器在启用时会弹窗提醒，但不会替你做决定；请留意角色卡片上的「⚠ 双加载器」标记，同一角色尽量只保留一侧启用。
          </p>
        </section>

        <section>
          <h3>角色识别与缩略图</h3>
          <ul>
            <li>角色由 Mod <strong>内容</strong>（mod.ini 中的游戏资源路径）自动识别，不依赖文件夹名；识别不了的会放进「未识别」，可导入时手动指定；</li>
            <li>EFF 仓库不单独生成角色封面，角色缩略图复用 XXMI 同名角色的封面；Mod 缩略图可拖入图片或 Ctrl+V 粘贴自定义（保存为仓库内的 <code>_cover.png</code>），未自定义时显示 Mod 自带的 <code>preview</code> 图。</li>
          </ul>
        </section>
      </div>

      {closeError && <div className="eff-notes-error" role="alert">{closeError}</div>}
      <div className="eff-notes-foot">
        <label className="eff-notes-dismiss" title="勾选后，管理器不再自动弹出本窗口；随时可以从顶栏「终末地 EFF 模组必看」按钮手动打开">
          <input
            type="checkbox"
            checked={noMore}
            onChange={(e) => toggleNoMore(e.target.checked)}
          />
          <span>不再自动提示</span>
        </label>
        <span className="eff-notes-foot-hint">本窗口置顶显示，可放在游戏旁随时对照 · Esc 或 ✕ 关闭</span>
        <button className="eff-notes-ok" onClick={close}>我知道了</button>
      </div>
    </div>
  );
}
