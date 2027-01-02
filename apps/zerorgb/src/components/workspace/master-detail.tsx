import { PAGE_MAX_W } from "@/lib/layout";
import { Fragment, useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { LayoutGrid, RefreshCw, TriangleAlert, type LucideIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { cn } from "cn";

const DEFAULT_LIST_WIDTH = 320;
const MIN_LIST_WIDTH = 240;
const MAX_LIST_WIDTH = 480;
const LIST_WIDTH_STORAGE_KEY = "zerorgb:master-detail-width";

function clampListWidth(width: number): number {
  return Math.min(MAX_LIST_WIDTH, Math.max(MIN_LIST_WIDTH, Math.round(width)));
}

function readStoredListWidth(): number {
  try {
    const raw = window.localStorage.getItem(LIST_WIDTH_STORAGE_KEY);
    if (!raw) return DEFAULT_LIST_WIDTH;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? clampListWidth(parsed) : DEFAULT_LIST_WIDTH;
  } catch {
    return DEFAULT_LIST_WIDTH;
  }
}

function writeStoredListWidth(width: number): void {
  try {
    window.localStorage.setItem(LIST_WIDTH_STORAGE_KEY, String(clampListWidth(width)));
  } catch {
    /* ignore storage failures */
  }
}

/** Indented child row shown under the selected item (e.g. a device zone). depth 1 nests under a depth 0 row. */
export interface MasterDetailSubItem {
  key: string;
  label: string;
  depth: 0 | 1;
  selected: boolean;
  onSelect: () => void;
}

export interface MasterDetailItem {
  key: string;
  label: string;
  sublabel: string;
  icon: LucideIcon;
  trailing?: ReactNode;
  errorMessage?: string;
  /** Rows listed under the item while it is selected. */
  subItems?: MasterDetailSubItem[];
}

/**
 * Shared two-column master-detail workspace layout.
 * Collapses the resizable left list (default 320px, 240..480px) into a horizontal strip below 900px.
 */
export function MasterDetail({
  title,
  loaded,
  rescanning,
  onRescan,
  listHeaderExtra,
  allLabel,
  allCountText,
  items,
  selectedKey,
  onSelect,
  detailTitle,
  detailSubtitle,
  detailIcon: DetailIcon,
  detailError,
  emptyState,
  controls,
  infoSections,
  tabs,
  tab,
  onTabChange,
  tabsExtra,
  fillHeight = false,
  fullWidth = false,
}: {
  title: string;
  loaded: boolean;
  rescanning: boolean;
  onRescan: () => void;
  listHeaderExtra?: ReactNode;
  allLabel: string;
  allCountText: string;
  items: MasterDetailItem[];
  selectedKey: string;
  onSelect: (key: string) => void;
  detailTitle: string;
  detailSubtitle: ReactNode;
  detailIcon: LucideIcon;
  detailError?: string;
  emptyState?: ReactNode;
  controls: ReactNode;
  infoSections?: ReactNode;
  /**
   * Optional detail tabs for a single selected item: the first tab shows `controls`, the others
   * show `infoSections`. Without tabs (or for "All") both are stacked.
   */
  tabs?: { value: string; label: ReactNode }[];
  tab?: string;
  onTabChange?: (value: string) => void;
  /** Optional control placed on the right end of the `tabs` bar. */
  tabsExtra?: ReactNode;
  /** Keep the detail pane locked to viewport height (no outer scrollbar) so inner panels scroll independently. */
  fillHeight?: boolean;
  /** Remove the default PAGE_MAX_W cap so the workspace fills wide/maximised windows. */
  fullWidth?: boolean;
}) {
  const { t } = useTranslation();
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const [listWidth, setListWidth] = useState<number>(readStoredListWidth);
  const listWidthRef = useRef(listWidth);
  useEffect(() => {
    listWidthRef.current = listWidth;
  });
  const [dragging, setDragging] = useState(false);

  const isAll = selectedKey === "all";
  const allKeys = ["all", ...items.map((x) => x.key)];
  const selectedIndex = Math.max(0, allKeys.indexOf(selectedKey));

  const updateWidth = useCallback((next: number, persist: boolean) => {
    const clamped = clampListWidth(next);
    setListWidth(clamped);
    if (persist) writeStoredListWidth(clamped);
  }, []);

  useEffect(() => {
    if (!dragging) return;
    const prevSelect = document.body.style.userSelect;
    const prevCursor = document.body.style.cursor;
    document.body.style.userSelect = "none";
    document.body.style.cursor = "col-resize";
    return () => {
      document.body.style.userSelect = prevSelect;
      document.body.style.cursor = prevCursor;
    };
  }, [dragging]);

  const startResize = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const startWidth = listWidthRef.current;
    setDragging(true);

    const onMove = (ev: PointerEvent) => {
      updateWidth(startWidth + (ev.clientX - startX), false);
    };
    const onEnd = (ev: PointerEvent) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      setDragging(false);
      updateWidth(startWidth + (ev.clientX - startX), true);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
  };

  const handleDividerKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    switch (e.key) {
      case "ArrowLeft":
        e.preventDefault();
        updateWidth(listWidth - 16, true);
        break;
      case "ArrowRight":
        e.preventDefault();
        updateWidth(listWidth + 16, true);
        break;
      case "Home":
        e.preventDefault();
        updateWidth(MIN_LIST_WIDTH, true);
        break;
      case "End":
        e.preventDefault();
        updateWidth(MAX_LIST_WIDTH, true);
        break;
    }
  };

  const moveFocus = (index: number) => {
    const total = allKeys.length;
    if (total === 0) return;
    const target = ((index % total) + total) % total;
    optionRefs.current[target]?.focus();
  };

  const handleKeyDown = (e: React.KeyboardEvent, index: number, key: string) => {
    switch (e.key) {
      case "ArrowDown":
      case "ArrowRight":
        e.preventDefault();
        moveFocus(index + 1);
        break;
      case "ArrowUp":
      case "ArrowLeft":
        e.preventDefault();
        moveFocus(index - 1);
        break;
      case "Home":
        e.preventDefault();
        moveFocus(0);
        break;
      case "End":
        e.preventDefault();
        moveFocus(allKeys.length - 1);
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        onSelect(key);
        break;
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-1 flex-col overflow-hidden min-[900px]:flex-row">
      {/* Left column: resizable list on desktop (>=900px), horizontal strip < 900px */}
      <aside
        style={{ "--master-width": `${listWidth}px` } as CSSProperties}
        className="flex shrink-0 flex-col border-b border-border bg-sidebar min-[900px]:h-full min-[900px]:w-[min(var(--master-width),230px)] min-[1200px]:w-[var(--master-width)] min-[900px]:border-b-0"
      >
        <div className="flex shrink-0 items-center justify-between gap-2 px-4 pt-4 pb-3">
          <h1 className="min-w-0 break-words text-base font-semibold tracking-tight text-foreground">{title}</h1>
          <Button
            variant="outline"
            size="icon-sm"
            className="shrink-0"
            onClick={onRescan}
            disabled={rescanning}
            aria-label={t("overview.rescan")}
            title={t("overview.rescan")}
          >
            <RefreshCw className={cn("size-4", rescanning && "animate-spin")} />
          </Button>
        </div>

        {listHeaderExtra && (
          <div className="flex shrink-0 flex-col gap-2 px-3 pb-3 empty:hidden">{listHeaderExtra}</div>
        )}

        {!loaded ? (
          <div className="flex gap-2 overflow-x-auto px-3 pb-3 min-[900px]:flex-col min-[900px]:overflow-x-hidden min-[900px]:overflow-y-auto">
            <Skeleton className="h-[52px] w-44 shrink-0 rounded-[8px] min-[900px]:w-full" />
            <Skeleton className="h-[52px] w-44 shrink-0 rounded-[8px] min-[900px]:w-full" />
            <Skeleton className="h-[52px] w-44 shrink-0 rounded-[8px] min-[900px]:w-full" />
          </div>
        ) : items.length === 0 ? null : (
          <div
            role="listbox"
            aria-label={title}
            className="flex flex-row gap-1.5 overflow-x-auto px-3 pb-3 min-[900px]:flex-1 min-[900px]:flex-col min-[900px]:gap-1 min-[900px]:overflow-x-hidden min-[900px]:overflow-y-auto min-[900px]:pb-4"
          >
            {/* Row 0: All */}
            <button
              ref={(el) => {
                optionRefs.current[0] = el;
              }}
              type="button"
              role="option"
              aria-selected={isAll}
              tabIndex={selectedIndex === 0 ? 0 : -1}
              onClick={() => onSelect("all")}
              onKeyDown={(e) => handleKeyDown(e, 0, "all")}
              className={cn(
                "flex min-h-[52px] shrink-0 items-center gap-3 rounded-[8px] px-3 py-2 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring min-w-[180px] max-w-[260px] min-[900px]:w-full min-[900px]:min-w-0 min-[900px]:max-w-none",
                isAll
                  ? "bg-sidebar-accent text-sidebar-accent-foreground dark:bg-[#26262A] dark:text-white"
                  : "text-sidebar-foreground hover:bg-sidebar-accent/50 dark:hover:bg-[#1E1E21]",
              )}
            >
              <LayoutGrid
                className={cn(
                  "size-4 shrink-0",
                  isAll ? "text-sidebar-accent-foreground dark:text-white" : "text-muted-foreground",
                )}
              />
              <div className="min-w-0 flex-1">
                <div className="line-clamp-2 break-words text-sm font-medium" title={allLabel}>
                  {allLabel}
                </div>
                <div
                  title={allCountText}
                  className={cn(
                    "break-words text-xs",
                    isAll ? "text-sidebar-accent-foreground/75 dark:text-white/70" : "text-muted-foreground",
                  )}
                >
                  {allCountText}
                </div>
              </div>
            </button>

            {/* Item rows */}
            {items.map((item, idx) => {
              const optionIndex = idx + 1;
              const selected = selectedKey === item.key;
              const Icon = item.icon;
              return (
                <Fragment key={item.key}>
                  <button
                    ref={(el) => {
                      optionRefs.current[optionIndex] = el;
                    }}
                    type="button"
                    role="option"
                    aria-selected={selected}
                    tabIndex={selectedIndex === optionIndex ? 0 : -1}
                    onClick={() => onSelect(item.key)}
                    onKeyDown={(e) => handleKeyDown(e, optionIndex, item.key)}
                    className={cn(
                      "flex min-h-[52px] shrink-0 items-center gap-3 rounded-[8px] px-3 py-2 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring min-w-[210px] max-w-[280px] min-[900px]:w-full min-[900px]:min-w-0 min-[900px]:max-w-none",
                      selected
                        ? "bg-sidebar-accent text-sidebar-accent-foreground dark:bg-[#26262A] dark:text-white"
                        : "text-sidebar-foreground hover:bg-sidebar-accent/50 dark:hover:bg-[#1E1E21]",
                    )}
                  >
                    <Icon
                      className={cn(
                        "size-4 shrink-0",
                        selected ? "text-sidebar-accent-foreground dark:text-white" : "text-muted-foreground",
                      )}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-start gap-1.5">
                        <span
                          className="min-w-0 flex-1 line-clamp-2 break-words text-sm font-medium"
                          title={item.label}
                        >
                          {item.label}
                        </span>
                        {item.errorMessage && (
                          <span
                            className="mt-1.5 size-2 shrink-0 rounded-full bg-destructive"
                            title={item.errorMessage}
                            aria-label={t("common.error")}
                          />
                        )}
                      </div>
                      <div
                        title={item.sublabel}
                        className={cn(
                          "break-words text-xs",
                          selected ? "text-sidebar-accent-foreground/75 dark:text-white/70" : "text-muted-foreground",
                        )}
                      >
                        {item.sublabel}
                      </div>
                    </div>
                    {item.trailing && <div className="shrink-0">{item.trailing}</div>}
                  </button>
                  {selected && item.subItems && item.subItems.length > 0 && (
                    <div
                      role="group"
                      aria-label={item.label}
                      className="contents min-[900px]:ml-[1.375rem] min-[900px]:flex min-[900px]:flex-col min-[900px]:gap-0.5 min-[900px]:border-l min-[900px]:border-sidebar-border min-[900px]:py-0.5 min-[900px]:pl-2.5 dark:min-[900px]:border-white/10"
                    >
                      {groupSubItems(item.subItems).map((g) => (
                        <Fragment key={g.head?.key ?? g.children[0]?.key}>
                          {g.head && <SubItemButton sub={g.head} />}
                          {g.children.length > 0 && (
                            <div className="contents min-[900px]:ml-3.5 min-[900px]:flex min-[900px]:flex-col min-[900px]:gap-0.5 min-[900px]:border-l min-[900px]:border-sidebar-border min-[900px]:py-0.5 min-[900px]:pl-2.5 dark:min-[900px]:border-white/10">
                              {g.children.map((sub) => (
                                <SubItemButton key={sub.key} sub={sub} />
                              ))}
                            </div>
                          )}
                        </Fragment>
                      ))}
                    </div>
                  )}
                </Fragment>
              );
            })}
          </div>
        )}
      </aside>

      {/* Resizable divider (desktop >= 900px only) */}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={t("workspace.resizeSidebar")}
        aria-valuemin={MIN_LIST_WIDTH}
        aria-valuemax={MAX_LIST_WIDTH}
        aria-valuenow={listWidth}
        tabIndex={0}
        onPointerDown={startResize}
        onDoubleClick={() => updateWidth(DEFAULT_LIST_WIDTH, true)}
        onKeyDown={handleDividerKeyDown}
        className="group relative hidden w-1.5 shrink-0 cursor-col-resize items-stretch justify-center outline-none select-none focus-visible:bg-ring/30 min-[900px]:flex -ml-px"
      >
        <span
          className={cn(
            "w-px bg-border transition-colors group-hover:bg-border-subtle group-focus-visible:bg-ring",
            dragging && "bg-ring",
          )}
        />
      </div>

      {/* Right column: detail + controls + info sections */}
      <div className={cn("min-w-0 flex-1", fillHeight ? "flex min-h-0 flex-col overflow-hidden" : "overflow-y-auto")}>
        <div
          className={cn(
            "mx-auto flex w-full flex-col p-3 min-[900px]:p-3.5 min-[1200px]:p-5",
            tabs ? "gap-2 min-[1200px]:gap-3" : "gap-3 min-[1200px]:gap-5",
            fillHeight && "min-h-0 flex-1",
            fullWidth ? "max-w-none" : PAGE_MAX_W,
          )}
        >
          {!loaded ? (
            <div className="flex flex-col gap-5">
              <Skeleton className="h-12 w-64 rounded-lg" />
              <Skeleton className="h-64 w-full rounded-[12px]" />
            </div>
          ) : items.length === 0 ? (
            emptyState
          ) : (
            <>
              <header className="flex shrink-0 items-start gap-3">
                <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-border bg-panel text-foreground">
                  <DetailIcon className="size-4.5" />
                </span>
                <div className="min-w-0 flex-1">
                  <h2 className="break-words text-base font-semibold tracking-tight text-foreground min-[1200px]:text-lg">
                    {detailTitle}
                  </h2>
                  <p className="break-words text-xs text-muted-foreground">{detailSubtitle}</p>
                </div>
              </header>

              {detailError && (
                <div
                  role="alert"
                  className="flex shrink-0 items-start gap-2 rounded-[12px] border border-destructive/60 bg-destructive/10 px-4 py-3 text-xs text-destructive"
                >
                  <TriangleAlert className="mt-0.5 size-4 shrink-0" />
                  <span className="min-w-0 break-words">{detailError}</span>
                </div>
              )}

              {tabs && tabs.length > 1 && !isAll ? (
                <>
                  <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border pb-1.5">
                    <Tabs value={tab ?? tabs[0].value} onValueChange={(v) => onTabChange?.(String(v))}>
                      <TabsList variant="line" className="justify-start">
                        {tabs.map((x) => (
                          <TabsTrigger key={x.value} value={x.value} className="flex-none px-3">
                            {x.label}
                          </TabsTrigger>
                        ))}
                      </TabsList>
                    </Tabs>
                    {tabsExtra && <div className="max-w-full overflow-x-auto">{tabsExtra}</div>}
                  </div>
                  {(tab ?? tabs[0].value) === tabs[0].value ? (
                    <section
                      className={cn(
                        "rounded-[12px] bg-panel p-4 min-[1200px]:p-5",
                        fillHeight && "flex min-h-0 flex-1 flex-col overflow-hidden pb-3 min-[1200px]:pb-4",
                      )}
                    >
                      {controls}
                    </section>
                  ) : (
                    infoSections
                  )}
                </>
              ) : (
                <>
                  <section
                    className={cn(
                      "rounded-[12px] bg-panel p-4 min-[1200px]:p-5",
                      fillHeight && "flex min-h-0 flex-1 flex-col overflow-hidden pb-3 min-[1200px]:pb-4",
                    )}
                  >
                    {controls}
                  </section>
                  {!isAll && !fillHeight && infoSections}
                </>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}

/** Splits sub-items into depth-0 rows, each followed by its depth-1 children. */
function groupSubItems(items: MasterDetailSubItem[]) {
  const groups: { head?: MasterDetailSubItem; children: MasterDetailSubItem[] }[] = [];
  for (const sub of items) {
    if (sub.depth === 0 || groups.length === 0)
      groups.push(sub.depth === 0 ? { head: sub, children: [] } : { children: [sub] });
    else groups.at(-1)?.children.push(sub);
  }
  return groups;
}

function SubItemButton({ sub }: { sub: MasterDetailSubItem }) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={sub.selected}
      title={sub.label}
      onClick={sub.onSelect}
      className={cn(
        "flex min-h-8 min-w-[120px] max-w-[200px] shrink-0 items-center rounded-[8px] px-2.5 py-1 text-left text-sm outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring min-[900px]:w-full min-[900px]:max-w-none",
        sub.selected
          ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground dark:bg-[#26262A] dark:text-white"
          : "text-muted-foreground hover:bg-sidebar-accent/50 hover:text-sidebar-foreground dark:hover:bg-[#1E1E21]",
      )}
    >
      <span className="min-w-0 truncate">{sub.label}</span>
    </button>
  );
}
