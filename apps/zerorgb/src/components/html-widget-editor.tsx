import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { basicSetup } from "codemirror";
import { html as htmlLang } from "@codemirror/lang-html";
import { css as cssLang } from "@codemirror/lang-css";
import { json as jsonLang } from "@codemirror/lang-json";
import { oneDark } from "@codemirror/theme-one-dark";
import { save } from "@tauri-apps/plugin-dialog";
import { AlertCircle, BookOpen, Braces, Download, Loader2, Save, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { HtmlEngineBanner } from "@/components/html-engine-banner";
import { Button } from "@/components/ui/button";
import { useHtmlEngine } from "@/hooks/use-html-engine";
import {
  exportHtmlWidget,
  getHtmlWidget,
  htmlContextSample,
  previewHtml,
  saveHtmlWidget,
  type HtmlDiagnostic,
  type HtmlTemplateContext,
  type HtmlWidgetManifest,
} from "@/lib/html-widgets";
import { errorMessage } from "@/lib/api";
import { notify } from "@/lib/notify";
import { cn } from "cn";

type EditorTab = "html" | "css" | "json";
type BottomTab = "problems" | "variables";

interface HtmlWidgetEditorProps {
  widgetId: string;
  onClose: () => void;
  onSaved?: () => void;
}

export function HtmlWidgetEditor({ widgetId, onClose, onSaved }: HtmlWidgetEditorProps) {
  const { t, i18n } = useTranslation();

  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [activeTab, setActiveTab] = useState<EditorTab>("html");
  const [bottomTab, setBottomTab] = useState<BottomTab>("problems");

  const [htmlText, setHtmlText] = useState("");
  const [cssText, setCssText] = useState("");
  const [jsonText, setJsonText] = useState("");
  const [manifest, setManifest] = useState<HtmlWidgetManifest | null>(null);

  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [renderMs, setRenderMs] = useState<number | null>(null);
  const [engineMissing, setEngineMissing] = useState(false);
  const [problems, setProblems] = useState<HtmlDiagnostic[]>([]);
  const [contextSample, setContextSample] = useState<HtmlTemplateContext | null>(null);

  const runPreview = useCallback(
    (html: string, css: string, json: string, w: number, h: number) => {
      let parsedManifest: HtmlWidgetManifest;
      try {
        parsedManifest = JSON.parse(json) as HtmlWidgetManifest;
      } catch (e) {
        setProblems([{ kind: "asset", message: `widget.json: ${String(e)}`, file: "widget.json" }]);
        return;
      }
      previewHtml({
        html,
        css,
        manifest: parsedManifest,
        width: w,
        height: h,
        round: false,
        timeMs: 0,
      })
        .then((res) => {
          setEngineMissing(Boolean(res.engine_missing));
          if (res.jpeg_data_url) setPreviewUrl(res.jpeg_data_url);
          else if (res.engine_missing) setPreviewUrl(null);
          setRenderMs(res.render_ms ?? null);
          setProblems(res.errors);
        })
        .catch((e) => {
          setProblems([{ kind: "render", message: errorMessage(e) }]);
        });
    },
    [],
  );

  const previewSize = useMemo(() => {
    try {
      const m = JSON.parse(jsonText) as HtmlWidgetManifest;
      const w = m.default_size?.w ?? 360;
      const h = m.default_size?.h ?? 360;
      return { w: Math.min(1920, Math.max(16, w)), h: Math.min(1920, Math.max(16, h)) };
    } catch {
      return { w: 360, h: 360 };
    }
  }, [jsonText]);

  const engine = useHtmlEngine(() => {
    setEngineMissing(false);
    runPreview(htmlText, cssText, jsonText, previewSize.w, previewSize.h);
    onSaved?.();
  });

  const editorHostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const docsRef = useRef({ html: "", css: "", json: "" });

  useEffect(() => {
    let dead = false;
    Promise.all([getHtmlWidget(widgetId), htmlContextSample().catch(() => null)])
      .then(([src, ctx]) => {
        if (dead) return;
        const jsonStr = JSON.stringify(src.manifest, null, 2);
        docsRef.current = { html: src.html, css: src.css, json: jsonStr };
        setManifest(src.manifest);
        setHtmlText(src.html);
        setCssText(src.css);
        setJsonText(jsonStr);
        setContextSample(ctx);
        setDirty(false);
      })
      .catch((e) => {
        if (!dead) notify.error(errorMessage(e));
      })
      .finally(() => {
        if (!dead) setLoading(false);
      });
    return () => {
      dead = true;
    };
  }, [widgetId]);

  const handleSave = useCallback(async () => {
    let parsedManifest: HtmlWidgetManifest;
    try {
      parsedManifest = JSON.parse(jsonText) as HtmlWidgetManifest;
    } catch (e) {
      setProblems([{ kind: "asset", message: `widget.json: ${String(e)}`, file: "widget.json" }]);
      setBottomTab("problems");
      return;
    }
    setSaving(true);
    try {
      const diags = await saveHtmlWidget(parsedManifest, htmlText, cssText);
      setManifest(parsedManifest);
      setProblems(diags);
      setDirty(false);
      onSaved?.();
      notify.success(t("displays.html.saved"));
    } catch (e) {
      notify.error(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }, [jsonText, htmlText, cssText, onSaved, t]);

  const saveRef = useRef(handleSave);
  useEffect(() => {
    saveRef.current = handleSave;
  }, [handleSave]);

  // Mount/reconfigure CodeMirror when activeTab or loading finishes
  useEffect(() => {
    if (loading || !editorHostRef.current) return;
    const doc = docsRef.current[activeTab];
    const langExt = activeTab === "html" ? htmlLang() : activeTab === "css" ? cssLang() : jsonLang();

    const state = EditorState.create({
      doc,
      extensions: [
        basicSetup,
        oneDark,
        langExt,
        keymap.of([
          {
            key: "Mod-s",
            run: () => {
              void saveRef.current();
              return true;
            },
          },
        ]),
        EditorView.updateListener.of((update) => {
          if (!update.docChanged) return;
          const next = update.state.doc.toString();
          docsRef.current[activeTab] = next;
          setDirty(true);
          if (activeTab === "html") setHtmlText(next);
          else if (activeTab === "css") setCssText(next);
          else setJsonText(next);
        }),
        EditorView.theme({
          "&": { height: "100%", fontSize: "13px" },
          ".cm-scroller": { overflow: "auto", fontFamily: "Consolas, ui-monospace, monospace" },
        }),
      ],
    });

    const view = new EditorView({ state, parent: editorHostRef.current });
    viewRef.current = view;
    return () => {
      view.destroy();
      viewRef.current = null;
    };
  }, [activeTab, loading]);

  // Debounced 300ms live backend preview
  useEffect(() => {
    if (loading) return;
    const timer = window.setTimeout(() => {
      runPreview(htmlText, cssText, jsonText, previewSize.w, previewSize.h);
    }, 300);
    return () => window.clearTimeout(timer);
  }, [loading, htmlText, cssText, jsonText, previewSize, runPreview]);

  const jumpToLine = (line: number | null | undefined, file?: string | null) => {
    if (file === "style.css" && activeTab !== "css") setActiveTab("css");
    else if (file === "widget.json" && activeTab !== "json") setActiveTab("json");
    else if (file === "widget.html" && activeTab !== "html") setActiveTab("html");

    window.setTimeout(() => {
      const view = viewRef.current;
      if (!view || !line) return;
      const clamped = Math.max(1, Math.min(line, view.state.doc.lines));
      const pos = view.state.doc.line(clamped).from;
      view.dispatch({
        selection: { anchor: pos },
        effects: EditorView.scrollIntoView(pos, { y: "center" }),
      });
      view.focus();
    }, 20);
  };

  const insertVariable = (expr: string) => {
    if (activeTab !== "html") setActiveTab("html");
    window.setTimeout(() => {
      const view = viewRef.current;
      if (!view) return;
      const snippet = `{{ ${expr} }}`;
      const { from, to } = view.state.selection.main;
      view.dispatch({
        changes: { from, to, insert: snippet },
        selection: { anchor: from + snippet.length },
      });
      view.focus();
    }, 20);
  };

  const variableItems = useMemo(() => {
    if (!contextSample) return [];
    const list: { expr: string; value: string }[] = [
      {
        expr: "now | strftime('%H:%M')",
        value: `${String(contextSample.now.hour).padStart(2, "0")}:${String(contextSample.now.minute).padStart(2, "0")}`,
      },
      { expr: "now.iso_date", value: contextSample.now.iso_date },
      { expr: "now.weekday_short", value: contextSample.now.weekday_short },
      { expr: "screen.width", value: String(contextSample.screen.width) },
      { expr: "screen.height", value: String(contextSample.screen.height) },
    ];
    for (const [groupName, group] of [
      ["cpu", contextSample.cpu],
      ["gpu", contextSample.gpu],
      ["ram", contextSample.ram],
      ["net", contextSample.net],
    ] as const) {
      for (const [k, s] of Object.entries(group)) {
        if (s) {
          list.push({ expr: `${groupName}.${k}.value | fixed(0)`, value: `${s.value.toFixed(1)} ${s.unit}` });
        }
      }
    }
    for (const [key, s] of Object.entries(contextSample.sensors)) {
      list.push({ expr: `sensors["${key}"].value | fixed(0)`, value: `${s.value.toFixed(1)} ${s.unit}` });
    }
    return list;
  }, [contextSample]);

  const docsUrl = i18n.language.startsWith("zh-TW")
    ? "https://github.com/sao-coding/zerorgb/blob/main/docs/widgets.zh-TW.md"
    : "https://github.com/sao-coding/zerorgb/blob/main/docs/widgets.md";

  const handleExport = async () => {
    try {
      const dest = await save({
        defaultPath: `${widgetId}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!dest) return;
      await exportHtmlWidget(widgetId, dest);
      notify.success(t("displays.html.exported"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-xs">
      <div className="flex h-[90vh] w-[94vw] max-w-[1440px] flex-col overflow-hidden rounded-xl border border-border bg-card shadow-2xl">
        {/* Header */}
        <div className="flex items-center justify-between border-b border-border px-4 py-2.5">
          <div className="flex items-center gap-3">
            <span className="text-sm font-semibold text-foreground">{manifest?.name ?? widgetId}</span>
            <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">
              {widgetId}
            </span>
            {dirty && (
              <span className="rounded bg-amber-500/15 px-2 py-0.5 text-[11px] font-medium text-amber-400">
                {t("displays.html.unsaved")}
              </span>
            )}
          </div>
          <div className="flex items-center gap-2">
            <a
              href={docsUrl}
              target="_blank"
              rel="noreferrer"
              className="inline-flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"
            >
              <BookOpen className="size-3.5" />
              {t("displays.html.docs")}
            </a>
            <Button size="sm" variant="outline" disabled={loading} onClick={() => void handleExport()}>
              <Download className="mr-1.5 size-3.5" />
              {t("displays.html.exportZip")}
            </Button>
            <Button size="sm" disabled={saving || loading} onClick={() => void handleSave()}>
              <Save className="mr-1.5 size-3.5" />
              {saving ? t("common.saving") : t("common.save")}
            </Button>
            <Button size="icon-sm" variant="ghost" onClick={onClose} aria-label={t("common.close")}>
              <X className="size-4" />
            </Button>
          </div>
        </div>

        {/* Main Split */}
        <div className="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-2">
          {/* Left: CodeMirror 6 */}
          <div className="flex min-h-0 flex-col border-r border-border">
            <div className="flex items-center gap-1 border-b border-border bg-muted/30 px-3 py-1.5">
              {(
                [
                  ["html", "widget.html"],
                  ["css", "style.css"],
                  ["json", "widget.json"],
                ] as const
              ).map(([tab, label]) => (
                <button
                  key={tab}
                  type="button"
                  onClick={() => setActiveTab(tab)}
                  className={cn(
                    "rounded-md px-3 py-1 font-mono text-xs transition-colors",
                    activeTab === tab
                      ? "bg-card text-foreground shadow-xs"
                      : "text-muted-foreground hover:text-foreground",
                  )}
                >
                  {label}
                </button>
              ))}
            </div>
            <div ref={editorHostRef} className="min-h-0 flex-1 overflow-hidden bg-[#282c34]" />
          </div>

          {/* Right: Preview + Problems/Variables */}
          <div className="flex min-h-0 flex-col">
            {/* Right Top: Live Preview */}
            <div className="flex flex-col border-b border-border p-3">
              <div className="mb-2 flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-medium text-foreground">{t("displays.html.preview")}</span>
                  {renderMs !== null && (
                    <span className="text-[11px] text-muted-foreground">{renderMs.toFixed(1)} ms</span>
                  )}
                </div>
                <span className="font-mono text-xs text-muted-foreground">
                  {previewSize.w} × {previewSize.h}
                </span>
              </div>
              <div className="flex h-[240px] items-center justify-center rounded-lg border border-border bg-black/80 p-2">
                {engineMissing || (engine.status && !engine.status.installed) ? (
                  <div className="flex max-w-xs flex-col items-center gap-2 text-center">
                    <p className="text-xs text-muted-foreground">{t("displays.html.engineMissing")}</p>
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={engine.downloading}
                      onClick={() => void engine.download()}
                    >
                      {engine.downloading ? (
                        <Loader2 className="mr-1.5 size-3.5 animate-spin" />
                      ) : (
                        <Download className="mr-1.5 size-3.5" />
                      )}
                      {engine.downloading ? t("displays.html.downloadingEngine") : t("displays.html.downloadEngine")}
                    </Button>
                  </div>
                ) : previewUrl ? (
                  <img src={previewUrl} alt="HTML preview" className={cn("max-h-full max-w-full object-contain")} />
                ) : (
                  <span className="text-xs text-muted-foreground">{t("common.loading")}</span>
                )}
              </div>
              {engine.status?.installed && engine.status.update_available && (
                <div className="mt-2">
                  <HtmlEngineBanner
                    status={engine.status}
                    downloading={engine.downloading}
                    progress={engine.progress}
                    onDownload={() => void engine.download()}
                  />
                </div>
              )}
            </div>

            {/* Right Bottom: Problems & Variables */}
            <div className="flex min-h-0 flex-1 flex-col">
              <div className="flex items-center gap-1 border-b border-border bg-muted/30 px-3 py-1.5">
                <button
                  type="button"
                  onClick={() => setBottomTab("problems")}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium",
                    bottomTab === "problems"
                      ? "bg-card text-foreground shadow-xs"
                      : "text-muted-foreground hover:text-foreground",
                  )}
                >
                  <AlertCircle className="size-3.5" />
                  {t("displays.html.problems")}
                  {problems.length > 0 && (
                    <span className="rounded-full bg-destructive/20 px-1.5 text-[10px] text-destructive">
                      {problems.length}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => setBottomTab("variables")}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium",
                    bottomTab === "variables"
                      ? "bg-card text-foreground shadow-xs"
                      : "text-muted-foreground hover:text-foreground",
                  )}
                >
                  <Braces className="size-3.5" />
                  {t("displays.html.variables")}
                </button>
              </div>

              <div className="min-h-0 flex-1 overflow-y-auto p-3">
                {bottomTab === "problems" ? (
                  problems.length === 0 ? (
                    <p className="text-xs text-muted-foreground">{t("displays.html.noProblems")}</p>
                  ) : (
                    <div className="flex flex-col gap-1.5">
                      {problems.map((p, idx) => (
                        <button
                          key={idx}
                          type="button"
                          onClick={() => jumpToLine(p.line, p.file)}
                          className="flex items-start gap-2 rounded-md border border-border/60 bg-muted/30 px-2.5 py-1.5 text-left text-xs hover:bg-muted"
                        >
                          <AlertCircle className="mt-0.5 size-3.5 shrink-0 text-amber-400" />
                          <div className="min-w-0 flex-1">
                            <span className="font-medium text-foreground">{p.message}</span>
                            {(p.file || p.line) && (
                              <span className="ml-2 font-mono text-[11px] text-muted-foreground">
                                {p.file ?? "widget.html"}
                                {p.line ? `:${p.line}` : ""}
                              </span>
                            )}
                          </div>
                        </button>
                      ))}
                    </div>
                  )
                ) : (
                  <div className="flex flex-col gap-1">
                    {variableItems.map((item) => (
                      <button
                        key={item.expr}
                        type="button"
                        onClick={() => insertVariable(item.expr)}
                        className="flex items-center justify-between rounded-md px-2.5 py-1.5 text-left text-xs hover:bg-muted"
                      >
                        <code className="font-mono text-foreground">{`{{ ${item.expr} }}`}</code>
                        <span className="font-mono text-[11px] text-muted-foreground">{item.value}</span>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
