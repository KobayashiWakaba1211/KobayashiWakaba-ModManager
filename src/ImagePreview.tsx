import { useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import "./ImagePreview.css";

type Payload = { path: string; title: string };

const ZOOM_MIN = 1;
const ZOOM_MAX = 6;

/** 与管理器共用主题偏好（emm-theme-pref），避免新窗口深浅色不一致 */
function applyTheme() {
  const saved = localStorage.getItem("emm-theme-pref");
  const pref = saved === "dark" || saved === "light" || saved === "system" ? saved : "system";
  document.documentElement.dataset.theme =
    pref === "system" ? (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light") : pref;
}
applyTheme();

export default function ImagePreview() {
  const [payload, setPayload] = useState<Payload | null>(null);
  const [zoom, setZoom] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [loadError, setLoadError] = useState(false);
  const [dragging, setDragging] = useState(false);
  const drag = useRef<{ sx: number; sy: number; ox: number; oy: number } | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);

  // 读取当前图片 + 监听后续切换（同一悬浮窗再次双击其它缩略图时更新）
  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    getCurrentWebviewWindow()
      .listen<Payload>("image-preview-changed", (event) => {
        if (alive) setPayload(event.payload);
      })
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => {});
    invoke<Payload | null>("get_image_preview")
      .then((p) => {
        if (alive && p) setPayload(p);
      })
      .catch(() => {});
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  // 切换图片时重置缩放与位置
  useEffect(() => {
    setZoom(1);
    setOffset({ x: 0, y: 0 });
    setLoadError(false);
  }, [payload?.path]);

  // Esc 关闭预览悬浮窗
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") void invoke("close_image_preview").catch(() => {});
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // 滚轮缩放（监听原生 wheel，允许 preventDefault）
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
      setZoom((z) => {
        const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(z * factor * 100) / 100));
        if (next === 1) setOffset({ x: 0, y: 0 });
        return next;
      });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  function setZoomKeep(next: number) {
    const z = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(next * 100) / 100));
    setZoom(z);
    if (z === 1) setOffset({ x: 0, y: 0 });
  }

  function onPointerDown(e: React.PointerEvent<HTMLDivElement>) {
    if (zoom <= 1 || e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { sx: e.clientX, sy: e.clientY, ox: offset.x, oy: offset.y };
    setDragging(true);
  }

  function onPointerMove(e: React.PointerEvent<HTMLDivElement>) {
    const d = drag.current;
    if (!d) return;
    setOffset({ x: d.ox + (e.clientX - d.sx), y: d.oy + (e.clientY - d.sy) });
  }

  function endDrag(e: React.PointerEvent<HTMLDivElement>) {
    if (!drag.current) return;
    drag.current = null;
    setDragging(false);
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      /* 已释放 */
    }
  }

  const src = payload?.path ? convertFileSrc(payload.path) : "";

  return (
    <div className="img-preview">
      <div
        ref={stageRef}
        className={`img-preview-stage ${zoom > 1 ? "zoomed" : ""} ${dragging ? "dragging" : ""}`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onDoubleClick={() => setZoomKeep(zoom > 1 ? 1 : 2)}
      >
        {!payload ? (
          <div className="img-preview-tip">正在加载图片…</div>
        ) : loadError ? (
          <div className="img-preview-tip">图片无法显示（文件可能已被移动或删除）</div>
        ) : (
          <img
            key={payload.path}
            src={src}
            alt={payload.title}
            draggable={false}
            onDragStart={(e) => e.preventDefault()}
            style={{ transform: `translate(${offset.x}px, ${offset.y}px) scale(${zoom})` }}
            onError={() => setLoadError(true)}
          />
        )}
        <div className="img-preview-hint">滚轮缩放 · 放大后拖动平移 · 双击切换缩放 · Esc 关闭</div>
      </div>
      <div
        className="img-preview-bar"
        onPointerDown={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        <div className="img-preview-title" title={payload?.title || ""}>
          {payload?.title || "图片预览"}
        </div>
        <div className="img-preview-actions">
          <button type="button" title="缩小" onClick={() => setZoomKeep(zoom / 1.25)}>−</button>
          <span className="img-preview-pct">{Math.round(zoom * 100)}%</span>
          <button type="button" title="放大" onClick={() => setZoomKeep(zoom * 1.25)}>＋</button>
          <button type="button" title="适应窗口" onClick={() => setZoomKeep(1)}>适应</button>
          <button
            type="button"
            className="close"
            title="关闭（Esc）"
            onClick={() => void invoke("close_image_preview").catch(() => {})}
          >
            ✕
          </button>
        </div>
      </div>
    </div>
  );
}
