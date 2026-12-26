// P016B P1-2：节点内嵌写词条。
//
// 选中画布上的节点后，节点正下方浮出这一条：预填它自己的提示词，改一句就能重画。
// 手不用离开节点、也不用开右侧抽屉 —— 抽屉仍然留给长对话。
//
// 只做「一行」是刻意的：通道、风格、数量那些还在抽屉和空格输入条里，这里出现
// 会把节点盖住，反而挡住要改的那张图。
import { useEffect, useRef } from "react";
import { Icon as CIcon } from "./lib/icon";

export interface InlineComposerProps {
  /** 画布容器内的屏幕坐标（左上角）与宽度 */
  left: number;
  top: number;
  width: number;
  /** 被引用的节点标题，用于提示「以什么为参考」 */
  title: string;
  /** 预填的提示词（节点自己的 prompt / 正文） */
  initial: string;
  busy: boolean;
  onCancel: () => void;
  onSubmit: (text: string) => void;
  onOpenDrawer: () => void;
  /** P024：视频草稿 / 视频节点改写时走视频通道 */
  video?: boolean;
}

export function InlineComposer({
  left,
  top,
  width,
  title,
  initial,
  busy,
  onCancel,
  onSubmit,
  onOpenDrawer,
  video = false,
}: InlineComposerProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    // 等一帧再聚焦：浮层是「单击后延迟出现」的，直接抢焦点会吞掉双击的第二次点击
    const timer = window.setTimeout(() => inputRef.current?.focus(), 30);
    return () => window.clearTimeout(timer);
  }, []);

  return (
    <div
      data-canvas-ui
      className="canvas-fade-in absolute z-40 rounded-2xl border border-[var(--border)] p-2 shadow-2xl backdrop-blur"
      style={{ left, top, width, background: "rgba(16,26,52,0.97)" }}
      role="dialog"
      aria-label="改写这个节点的提示词"
    >
      <div className="flex items-center gap-1.5">
        <span className="pl-1 text-[var(--accent)]">
          <CIcon name="sparkles" size={14} />
        </span>
        <input
          ref={inputRef}
          defaultValue={initial}
          placeholder={video ? "写清要生成什么视频，用这张当参考…" : "写清要画什么，用这张当参考…"}
          aria-label="提示词"
          className="min-w-0 flex-1 bg-transparent text-[13.5px] text-[var(--text)] outline-none placeholder:text-[var(--dim)]"
          style={{ minHeight: 0 }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              event.preventDefault();
              const text = event.currentTarget.value.trim();
              if (text && !busy) onSubmit(text);
            }
            if (event.key === "Escape") {
              event.preventDefault();
              onCancel();
            }
          }}
        />
        <button
          type="button"
          aria-label="打开对话抽屉"
          title="内容较长？去对话抽屉写"
          className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[var(--dim)] transition hover:bg-white/10 hover:text-[var(--text)]"
          style={{ minHeight: 0 }}
          onClick={onOpenDrawer}
        >
          <CIcon name="chat" size={14} />
        </button>
        <button
          type="button"
          aria-label="收起写词条"
          title="收起 (Esc)"
          className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[var(--dim)] transition hover:bg-white/10 hover:text-[var(--text)]"
          style={{ minHeight: 0 }}
          onClick={onCancel}
        >
          <CIcon name="x" size={13} />
        </button>
        <button
          type="button"
          aria-label="按这句生成"
          title="生成 (Enter)"
          disabled={busy}
          className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full transition-transform hover:scale-105 disabled:opacity-40"
          style={{ background: "var(--accent)", color: "var(--on-accent)" }}
          onClick={() => {
            const text = inputRef.current?.value.trim() ?? "";
            if (text) onSubmit(text);
          }}
        >
          <svg
            width="13"
            height="13"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
          >
            <path d="M22 2 11 13" />
            <path d="M22 2 15 22l-4-9-9-4z" />
          </svg>
        </button>
      </div>
      <p className="mt-1.5 truncate pl-1 text-[10.5px] leading-none text-[var(--dim)]">
        以「{title}」为参考{video ? "生成视频" : "生成"} · Enter 发起 · Esc 收起
      </p>
    </div>
  );
}
