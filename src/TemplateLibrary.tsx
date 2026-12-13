// P016B P1-8：模板库（侧边栏里的模板视图）。
//
// 一个模板 = 一个分组的「工作流骨架」：节点、连线、相对位置、提示词，外加一张预览图。
// 这里只负责看图、搜索、放到画布、删除；「存成模板」的入口在画布上的分组标题栏（书签图标）。
//
// 240px 宽的侧边栏，所以一列卡片：预览 + 标题 + 标签 + 两个动作。
import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type Template } from "./api";
import { Icon } from "./lib/icon";

export interface TemplateLibraryProps {
  onBack: () => void;
  /** 放到当前画布（落点由 App 决定：视口中心） */
  onApply: (template: Template) => void;
  onNotice: (text: string, tone?: "info" | "error") => void;
}

export function TemplateLibrary({ onBack, onApply, onNotice }: TemplateLibraryProps) {
  const queryClient = useQueryClient();
  const templatesQuery = useQuery({
    queryKey: ["templates"],
    queryFn: () => api.listTemplates({}),
  });
  const templates = useMemo(() => templatesQuery.data ?? [], [templatesQuery.data]);
  const [query, setQuery] = useState("");
  const [confirmId, setConfirmId] = useState<string | null>(null);

  const invalidate = () => void queryClient.invalidateQueries({ queryKey: ["templates"] });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => api.deleteTemplate({ templateId: id }),
    onSuccess: () => {
      invalidate();
      setConfirmId(null);
      onNotice("模板已删除");
    },
    onError: (error) =>
      onNotice(
        `删除失败：${error instanceof Error ? error.message : String(error)}`,
        "error",
      ),
  });

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return templates;
    return templates.filter(
      (template) =>
        template.title.toLowerCase().includes(q) ||
        template.note.toLowerCase().includes(q) ||
        template.tags.some((tag) => tag.toLowerCase().includes(q)),
    );
  }, [templates, query]);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-8 items-center gap-1 pl-0.5">
        <button
          type="button"
          aria-label="返回画布"
          title="返回"
          className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-[var(--dim)] transition-colors hover:bg-white/10 hover:text-[var(--text)]"
          onClick={onBack}
        >
          <Icon name="chevron-left" size={16} />
        </button>
        <span className="text-sm font-semibold">模板</span>
        <span className="ml-auto pr-1 text-[11px] text-[var(--dim)]">
          {templates.length}
        </span>
      </div>

      <input
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        placeholder="搜模板名、标签或备注"
        aria-label="搜索模板"
        className="mb-2 w-full rounded-lg border border-[var(--border)] bg-[rgba(6,12,29,0.6)] px-2.5 py-1.5 text-[12.5px] text-[var(--text)] outline-none placeholder:text-[var(--dim)] focus:border-[var(--accent)]"
      />

      <div className="min-h-0 flex-1 overflow-y-auto">
        {filtered.length === 0 ? (
          <p className="px-2 py-4 text-[12px] leading-relaxed text-[var(--dim)]">
            {templates.length === 0
              ? "还没有模板。在画布上选一个分组，点组标题栏的书签图标就能把它存成模板 —— 节点结构、提示词、连线都会带上。"
              : "没有匹配的模板"}
          </p>
        ) : (
          <div className="flex flex-col gap-2">
            {filtered.map((template) => (
              <div
                key={template.id}
                className="overflow-hidden rounded-xl border border-[var(--border)]"
                style={{ background: "var(--bg-deep)" }}
              >
                <div className="relative h-24 w-full bg-white/5">
                  {template.previewUrl ? (
                    <img
                      src={template.previewUrl}
                      alt=""
                      className="h-full w-full object-cover"
                      loading="lazy"
                    />
                  ) : (
                    <span className="flex h-full w-full items-center justify-center text-[var(--dim)]">
                      <Icon name="layers" size={22} />
                    </span>
                  )}
                  <span className="absolute bottom-1 right-1 rounded-full bg-[rgba(6,12,29,0.72)] px-1.5 py-0.5 text-[10px] text-[var(--text)]">
                    {template.nodeCount} 个节点
                  </span>
                </div>
                <div className="px-2 py-1.5">
                  <p className="truncate text-[12.5px] font-medium" title={template.title}>
                    {template.title}
                  </p>
                  {template.note && (
                    <p className="truncate text-[11px] text-[var(--dim)]" title={template.note}>
                      {template.note}
                    </p>
                  )}
                  {template.tags.length > 0 && (
                    <div className="mt-1 flex flex-wrap gap-1">
                      {template.tags.map((tag) => (
                        <span
                          key={tag}
                          className="rounded-full border border-[var(--border)] px-1.5 py-0.5 text-[10px] text-[var(--dim)]"
                        >
                          {tag}
                        </span>
                      ))}
                    </div>
                  )}
                  <div className="mt-1.5 flex items-center gap-1">
                    <button
                      type="button"
                      aria-label={`把模板「${template.title}」放到画布`}
                      title="放到画布视口中心"
                      className="flex h-7 flex-1 items-center justify-center gap-1 rounded-lg text-[11.5px] font-medium"
                      style={{ background: "var(--accent)", color: "var(--on-accent)" }}
                      onClick={() => onApply(template)}
                    >
                      <Icon name="plus" size={12} />
                      放到画布
                    </button>
                    <button
                      type="button"
                      aria-label={`删除模板「${template.title}」`}
                      title="删除模板（不影响画布上已有的节点）"
                      className="inline-flex h-7 items-center justify-center rounded-lg px-2 text-[11.5px]"
                      style={
                        confirmId === template.id
                          ? { background: "#b3402e", color: "#fff" }
                          : { color: "var(--dim)" }
                      }
                      onClick={() => {
                        if (confirmId === template.id) {
                          deleteMutation.mutate(template.id);
                        } else {
                          setConfirmId(template.id);
                          window.setTimeout(
                            () => setConfirmId((id) => (id === template.id ? null : id)),
                            3200,
                          );
                        }
                      }}
                    >
                      {confirmId === template.id ? "确认" : <Icon name="trash" size={12} />}
                    </button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
