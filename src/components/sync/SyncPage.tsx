import { DeviceBar } from "@components/DeviceBar";
import { useItunesSync } from "@hooks/useItunesSync";
import type { UsbBrowser } from "@hooks/useUsbBrowser";
import { fmtSize } from "@lib/format";
import type {
  Diff,
  DiffItem,
  KindTarget,
  LastSync,
  LibrarySummary,
  Pid,
  PlaylistSummary,
  RunSummary,
  Selection,
  SyncProgress,
  SyncSkip,
  SyncTarget,
  UnitLists,
} from "@lib/types";
import { cn } from "@lib/utils";
import { Button } from "@ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@ui/card";
import { Input } from "@ui/input";
import { FolderOpen } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";

const PANE = "flex min-h-0 flex-col gap-2 rounded-lg border p-4 text-[13px]";
const LABEL = "text-[11px] font-semibold tracking-[0.06em] text-muted-foreground uppercase";

export function SyncPage({ usb }: { usb: UsbBrowser }) {
  const { t } = useTranslation();
  const sync = useItunesSync(usb.udid, usb.paired);
  return (
    <Card className="flex min-h-0 flex-col min-[860px]:flex-1">
      <CardHeader>
        <CardTitle className="text-[13px] tracking-[0.06em] text-muted-foreground uppercase">
          {t("tab.itunesSync")}
        </CardTitle>
      </CardHeader>
      <CardContent className="flex min-h-0 flex-1 flex-col gap-3">
        <DeviceBar
          usb={usb}
          onRefresh={() => {
            void usb.refresh();
            void sync.reload();
          }}
        />
        {!usb.paired ? (
          <p className="py-6 text-center text-[13px] text-muted-foreground">
            {t("sync.needDevice")}
          </p>
        ) : sync.library === null ? (
          <div className="mt-2 flex flex-col items-center gap-2.5 rounded-lg border border-dashed p-6 text-center">
            <p className="text-sm font-medium">{t("sync.pickTitle")}</p>
            <Button onClick={() => void sync.pickLibrary()} disabled={sync.loading}>
              {t("sync.pickButton")}
            </Button>
            <p className="max-w-[460px] text-xs leading-relaxed text-muted-foreground">
              {t("sync.pickHint")}
            </p>
            {sync.error ? <p className="text-xs text-destructive">{sync.error}</p> : null}
          </div>
        ) : (
          <div className="grid min-h-0 flex-1 gap-3 min-[860px]:grid-cols-3">
            <LibraryPane library={sync.library} loading={sync.loading} onPick={sync.pickLibrary} />
            <TargetPane library={sync.library} target={sync.target} onChange={sync.setTarget} />
            <DiffPane
              diff={sync.diff}
              loading={sync.loading}
              error={sync.error}
              running={sync.running}
              progress={sync.progress}
              summary={sync.summary}
              lastSync={sync.lastSync}
              restored={sync.restored}
              actionError={sync.actionError}
              onRun={sync.runSync}
              onCancel={sync.cancelSync}
              onRestore={sync.restoreSync}
            />
          </div>
        )}
      </CardContent>
    </Card>
  );
}

function LibraryPane({
  library,
  loading,
  onPick,
}: {
  library: LibrarySummary;
  loading: boolean;
  onPick: () => Promise<void>;
}) {
  const { t } = useTranslation();
  return (
    <div className={PANE}>
      <div className="flex items-center justify-between gap-2">
        <span className={LABEL}>{t("sync.library")}</span>
        <Button
          variant="outline"
          size="sm"
          className="size-8 shrink-0 p-0"
          aria-label={t("sync.changeLibrary")}
          title={t("sync.changeLibrary")}
          onClick={() => void onPick()}
          disabled={loading}
        >
          <FolderOpen className="size-4" strokeWidth={1.7} />
        </Button>
      </div>
      <code className="text-xs [overflow-wrap:anywhere]">{library.path}</code>
      <div className="flex gap-4">
        <Stat n={library.songs} label={t("library.songs")} />
        <Stat n={library.videos} label={t("library.videos")} />
        <Stat n={library.playlists.length} label={t("library.playlists")} />
      </div>
      <p className="text-xs text-muted-foreground">
        {t("sync.libraryVersion", { version: library.version })}
      </p>
      {library.missing_files > 0 ? (
        <p className="text-xs text-muted-foreground">
          {t("sync.missingFiles", { n: library.missing_files })}
        </p>
      ) : null}
      {library.unsupported > 0 ? (
        <p className="text-xs text-muted-foreground">
          {t("sync.unsupported", { n: library.unsupported })}
        </p>
      ) : null}
    </div>
  );
}

function Stat({ n, label }: { n: number; label: string }) {
  return (
    <div>
      <div className="text-lg font-semibold tabular-nums">{n}</div>
      <div className="text-[11px] text-muted-foreground">{label}</div>
    </div>
  );
}

type UnitCategory = "playlists" | "artists" | "albums" | "genres";

const EMPTY_SELECTION: Selection = { playlists: [], artists: [], albums: [], genres: [] };

function TargetPane({
  library,
  target,
  onChange,
}: {
  library: LibrarySummary;
  target: SyncTarget;
  onChange: (t: SyncTarget) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [songCat, setSongCat] = useState<UnitCategory>("playlists");
  const [videoCat, setVideoCat] = useState<UnitCategory>("artists");
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const toggle = (list: string[], v: string, on: boolean) =>
    on ? [...list, v] : list.filter((x) => x !== v);
  const songSel = target.songs === "All" ? EMPTY_SELECTION : target.songs.Selected;
  const videoSel = target.videos === "All" ? EMPTY_SELECTION : target.videos.Selected;
  return (
    <div className={PANE}>
      <span className={LABEL}>{t("sync.target")}</span>
      <Input
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder={t("sync.filterUnits")}
        aria-label={t("sync.filterUnits")}
        className="h-7 text-xs"
      />
      <UnitSection
        label={t("sync.kindMusic")}
        allLabel={t("sync.targetAllSongs")}
        selectedLabel={t("sync.targetSelectedMusic")}
        radioName="sync-target-songs"
        target={target.songs}
        onTarget={(v) => void onChange({ ...target, songs: v })}
        units={library.song_units}
        playlists={library.playlists}
        cat={songCat}
        onCat={setSongCat}
        q={q}
        sel={songSel}
        onSel={(patch) =>
          void onChange({ ...target, songs: { Selected: { ...songSel, ...patch } } })
        }
        toggle={toggle}
      />
      <UnitSection
        label={t("library.videos")}
        allLabel={t("sync.targetAllVideos")}
        selectedLabel={t("sync.targetSelectedVideos")}
        radioName="sync-target-videos"
        target={target.videos}
        onTarget={(v) => void onChange({ ...target, videos: v })}
        units={library.video_units}
        cat={videoCat}
        onCat={setVideoCat}
        q={q}
        sel={videoSel}
        onSel={(patch) =>
          void onChange({ ...target, videos: { Selected: { ...videoSel, ...patch } } })
        }
        toggle={toggle}
      />
      <p className="text-xs text-muted-foreground">{t("sync.smartNote")}</p>
    </div>
  );
}

function UnitSection({
  label,
  allLabel,
  selectedLabel,
  radioName,
  target,
  onTarget,
  units,
  playlists,
  cat,
  onCat,
  q,
  sel,
  onSel,
  toggle,
}: {
  label: string;
  allLabel: string;
  selectedLabel: string;
  radioName: string;
  target: KindTarget;
  onTarget: (t: KindTarget) => void;
  units: UnitLists;
  playlists?: PlaylistSummary[];
  cat: UnitCategory;
  onCat: (c: UnitCategory) => void;
  q: string;
  sel: Selection;
  onSel: (patch: Partial<Selection>) => void;
  toggle: (list: string[], v: string, on: boolean) => string[];
}) {
  const { t } = useTranslation();
  const all = target === "All";
  const counts: Record<UnitCategory, number> = {
    playlists: sel.playlists.length,
    artists: sel.artists.length,
    albums: sel.albums.length,
    genres: sel.genres.length,
  };
  const tabs: { key: UnitCategory; label: string }[] = [
    ...(playlists ? [{ key: "playlists" as const, label: t("library.playlists") }] : []),
    { key: "artists", label: t("library.artists") },
    { key: "albums", label: t("library.albums") },
    { key: "genres", label: t("library.genres") },
  ];
  const playlistRows = (playlists ?? []).filter((p) => !q || p.name.toLowerCase().includes(q));
  const artists = units.artists.filter((a) => !q || a.name.toLowerCase().includes(q));
  const albums = units.albums.filter(
    (a) => !q || a.album.toLowerCase().includes(q) || a.artist.toLowerCase().includes(q),
  );
  const genres = units.genres.filter((g) => !q || g.name.toLowerCase().includes(q));
  const count = (n: number) => (
    <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
      {t("sync.trackCount", { n })}
    </span>
  );
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-1">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[11px] font-semibold text-foreground">{label}</span>
        <label className="flex cursor-pointer items-center gap-1 text-xs">
          <input
            type="radio"
            name={radioName}
            className="size-3.5 accent-primary"
            checked={all}
            onChange={() => onTarget("All")}
          />
          {allLabel}
        </label>
        <label className="flex cursor-pointer items-center gap-1 text-xs">
          <input
            type="radio"
            name={radioName}
            className="size-3.5 accent-primary"
            checked={!all}
            onChange={() => onTarget({ Selected: sel })}
          />
          {selectedLabel}
        </label>
      </div>
      <div className={cn("flex flex-wrap items-center gap-1", all && "opacity-50")}>
        {tabs.map((tab) => (
          <button
            key={tab.key}
            type="button"
            onClick={() => onCat(tab.key)}
            className={cn(
              "cursor-pointer rounded-md border px-2 py-0.5 text-xs",
              cat === tab.key
                ? "border-ring bg-accent/60 font-medium"
                : "text-muted-foreground hover:bg-accent/30",
            )}
          >
            {tab.label}
            {counts[tab.key] > 0 ? (
              <span className="ml-1 tabular-nums">{counts[tab.key]}</span>
            ) : null}
          </button>
        ))}
      </div>
      <div
        className={cn(
          "flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto pl-1",
          all && "opacity-50",
        )}
      >
        {cat === "playlists" &&
          (playlistRows.length === 0 ? (
            <span className="text-xs text-muted-foreground">{t("sync.noPlaylists")}</span>
          ) : (
            playlistRows.map((p) => (
              <label key={p.pid} className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  className="size-3.5 accent-primary"
                  disabled={all}
                  checked={sel.playlists.includes(p.pid)}
                  onChange={(e) =>
                    onSel({ playlists: toggle(sel.playlists, p.pid, e.target.checked) })
                  }
                />
                <span className="min-w-0 flex-1 truncate" title={p.name}>
                  {p.name}
                </span>
                {count(p.track_count)}
              </label>
            ))
          ))}
        {cat === "artists" &&
          artists.map((a) => (
            <label key={a.name} className="flex cursor-pointer items-center gap-2">
              <input
                type="checkbox"
                className="size-3.5 accent-primary"
                disabled={all}
                checked={sel.artists.includes(a.name)}
                onChange={(e) => onSel({ artists: toggle(sel.artists, a.name, e.target.checked) })}
              />
              <span className="min-w-0 flex-1 truncate" title={a.name}>
                {a.name}
              </span>
              {count(a.count)}
            </label>
          ))}
        {cat === "albums" &&
          albums.map((a) => {
            const checked = sel.albums.some((x) => x.album === a.album && x.artist === a.artist);
            const title = a.artist ? `${a.album} — ${a.artist}` : a.album;
            return (
              <label
                key={`${a.album}\u0000${a.artist}`}
                className="flex cursor-pointer items-center gap-2"
              >
                <input
                  type="checkbox"
                  className="size-3.5 accent-primary"
                  disabled={all}
                  checked={checked}
                  onChange={(e) =>
                    onSel({
                      albums: e.target.checked
                        ? [...sel.albums, { album: a.album, artist: a.artist }]
                        : sel.albums.filter((x) => !(x.album === a.album && x.artist === a.artist)),
                    })
                  }
                />
                <span className="min-w-0 flex-1 truncate" title={title}>
                  {title}
                </span>
                {count(a.count)}
              </label>
            );
          })}
        {cat === "genres" &&
          genres.map((g) => (
            <label key={g.name} className="flex cursor-pointer items-center gap-2">
              <input
                type="checkbox"
                className="size-3.5 accent-primary"
                disabled={all}
                checked={sel.genres.includes(g.name)}
                onChange={(e) => onSel({ genres: toggle(sel.genres, g.name, e.target.checked) })}
              />
              <span className="min-w-0 flex-1 truncate" title={g.name}>
                {g.name}
              </span>
              {count(g.count)}
            </label>
          ))}
      </div>
    </div>
  );
}

function DiffPane({
  diff,
  loading,
  error,
  running,
  progress,
  summary,
  lastSync,
  restored,
  actionError,
  onRun,
  onCancel,
  onRestore,
}: {
  diff: Diff | null;
  loading: boolean;
  error: string | null;
  running: boolean;
  progress: SyncProgress | null;
  summary: RunSummary | null;
  lastSync: LastSync | null;
  restored: boolean;
  actionError: string | null;
  onRun: (skip: SyncSkip) => Promise<void>;
  onCancel: () => Promise<void>;
  onRestore: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const [selection, setSelection] = useState<{ diff: Diff; unchecked: Set<string> } | null>(null);
  if (error) {
    return (
      <div className={PANE}>
        <span className={LABEL}>{t("sync.diff")}</span>
        <p className="text-xs text-destructive">{t("sync.previewError", { error })}</p>
      </div>
    );
  }
  if (!diff) {
    return (
      <div className={PANE}>
        <span className={LABEL}>{t("sync.diff")}</span>
        {loading ? <p className="text-xs text-muted-foreground">{t("sync.loading")}</p> : null}
      </div>
    );
  }
  // Why: unchecked choices belong to one diff instance; a refreshed diff resets
  // them so stale PIDs never leak into the skip list.
  const unchecked = selection && selection.diff === diff ? selection.unchecked : EMPTY_UNCHECKED;
  const setUnchecked = (fn: (s: Set<string>) => Set<string>) =>
    setSelection({ diff, unchecked: fn(unchecked) });
  const toggle = (key: string, on: boolean) =>
    setUnchecked((prev) => {
      const next = new Set(prev);
      if (on) next.delete(key);
      else next.add(key);
      return next;
    });
  const toggleAll = (cat: DiffCategory, pids: Pid[], on: boolean) =>
    setUnchecked((prev) => {
      const next = new Set(prev);
      for (const pid of pids) {
        const k = `${cat}:${pid}`;
        if (on) next.delete(k);
        else next.add(k);
      }
      return next;
    });
  const byKind = (kind: "song" | "video") => ({
    adds: diff.adds.filter((d) => d.kind === kind),
    updates: diff.updates.filter((d) => d.kind === kind),
    removes: diff.removes.filter((d) => d.kind === kind),
  });
  const song = byKind("song");
  const video = byKind("video");
  const size = (k: typeof song) => k.adds.length + k.updates.length + k.removes.length;
  const addSize = diff.adds.reduce((n, d) => n + d.size, 0);
  const skipFor = (cat: DiffCategory, items: DiffItem[]) =>
    items.filter((d) => unchecked.has(`${cat}:${d.pid}`)).map((d) => d.pid);
  const skip: SyncSkip = {
    adds: skipFor("adds", diff.adds),
    updates: skipFor("updates", diff.updates),
    removes: skipFor("removes", diff.removes),
  };
  const checkedCount =
    diff.adds.length +
    diff.updates.length +
    diff.removes.length -
    skip.adds.length -
    skip.updates.length -
    skip.removes.length;
  const groupProps = { unchecked, onToggle: toggle, onToggleAll: toggleAll, running };
  return (
    <div className={PANE}>
      <span className={LABEL}>{t("sync.diff")}</span>
      {size(song) + size(video) === 0 ? (
        <p className="text-muted-foreground">{t("sync.inSync")}</p>
      ) : null}
      {size(song) + size(video) > 0 ? (
        <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto">
          <DiffSection
            label={t("sync.kindMusic")}
            groups={song}
            total={size(song)}
            {...groupProps}
          />
          <DiffSection
            label={t("library.videos")}
            groups={video}
            total={size(video)}
            {...groupProps}
          />
        </div>
      ) : null}
      {diff.adopts > 0 ? (
        <p className="text-xs text-muted-foreground">{t("sync.adopts", { n: diff.adopts })}</p>
      ) : null}
      {diff.free_bytes !== null && addSize > 0 ? (
        <p className="text-xs text-muted-foreground">
          {t("sync.spaceLine", { add: fmtSize(addSize), free: fmtSize(diff.free_bytes) })}
        </p>
      ) : null}
      {diff.first_sync_for_ios ? (
        <p className="rounded-md border border-amber-500/40 px-2 py-1.5 text-xs text-amber-400">
          {t("sync.firstSyncForIos", { version: diff.ios_version ?? "" })}
        </p>
      ) : null}
      <div className="mt-auto flex flex-col gap-1.5 border-t pt-2">
        {actionError ? <p className="text-xs text-destructive">{actionError}</p> : null}
        {running && progress ? <ProgressLine progress={progress} /> : null}
        {summary && !running ? (
          <p className="text-xs text-muted-foreground">
            {summary.cancelled
              ? t("sync.cancelled")
              : t("sync.doneSummary", {
                  added: summary.added,
                  updated: summary.updated,
                  removed: summary.removed,
                })}
          </p>
        ) : null}
        {restored && !running ? (
          <p className="text-xs text-muted-foreground">{t("sync.restored")}</p>
        ) : null}
        <div className="flex items-center gap-2">
          {running ? (
            <Button variant="outline" size="sm" onClick={() => void onCancel()}>
              {t("sync.cancelButton")}
            </Button>
          ) : (
            <Button
              size="sm"
              disabled={!diff || loading || checkedCount === 0}
              onClick={() => void onRun(skip)}
            >
              {t("sync.syncButton")}
            </Button>
          )}
          {lastSync && !running ? (
            <Button variant="outline" size="sm" onClick={() => void onRestore()}>
              {t("sync.undoButton")}
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function ProgressLine({ progress }: { progress: SyncProgress }) {
  const { t } = useTranslation();
  const phase =
    progress.phase === "backup"
      ? t("sync.phaseBackup")
      : progress.phase === "copy"
        ? t("sync.phaseCopy")
        : progress.phase === "cleanup"
          ? t("sync.phaseCleanup")
          : t("sync.phaseWrite");
  return (
    <p className="truncate text-xs text-muted-foreground">
      {phase}
      {progress.total > 0 ? ` ${progress.done}/${progress.total}` : ""}
      {progress.current ? ` ${progress.current}` : ""}
    </p>
  );
}

type DiffCategory = "adds" | "updates" | "removes";

const EMPTY_UNCHECKED: Set<string> = new Set();

interface GroupProps {
  unchecked: Set<string>;
  onToggle: (key: string, on: boolean) => void;
  onToggleAll: (cat: DiffCategory, pids: Pid[], on: boolean) => void;
  running: boolean;
}

function DiffSection({
  label,
  groups,
  total,
  unchecked,
  onToggle,
  onToggleAll,
  running,
}: {
  label: string;
  groups: { adds: DiffItem[]; updates: DiffItem[]; removes: DiffItem[] };
  total: number;
} & GroupProps) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-[11px] font-semibold text-foreground">
        {label}
        <span className="ml-1.5 text-xs font-normal text-muted-foreground tabular-nums">
          {total}
        </span>
      </span>
      {total === 0 ? (
        <p className="text-xs text-muted-foreground">{t("sync.noChangesForKind")}</p>
      ) : null}
      <DiffGroup
        title={t("sync.adds")}
        tone="add"
        category="adds"
        items={groups.adds}
        total={groups.adds.length}
        unchecked={unchecked}
        onToggle={onToggle}
        onToggleAll={onToggleAll}
        running={running}
      />
      <DiffGroup
        title={t("sync.updates")}
        tone="plain"
        category="updates"
        items={groups.updates}
        total={groups.updates.length}
        unchecked={unchecked}
        onToggle={onToggle}
        onToggleAll={onToggleAll}
        running={running}
      />
      <DiffGroup
        title={t("sync.removes")}
        tone="remove"
        category="removes"
        items={groups.removes}
        total={groups.removes.length}
        unchecked={unchecked}
        onToggle={onToggle}
        onToggleAll={onToggleAll}
        running={running}
      />
    </div>
  );
}

function DiffGroup({
  title,
  tone,
  category,
  items,
  total,
  unchecked,
  onToggle,
  onToggleAll,
  running,
}: {
  title: string;
  tone: "add" | "remove" | "plain";
  category: DiffCategory;
  items: DiffItem[];
  total: number;
} & GroupProps) {
  const { t } = useTranslation();
  if (total === 0) return null;
  const bytes = items.reduce((n, d) => n + d.size, 0);
  const keyFor = (pid: Pid) => `${category}:${pid}`;
  const allChecked = items.every((d) => !unchecked.has(keyFor(d.pid)));
  return (
    <div className="shrink-0 rounded-lg border">
      <div
        className={cn(
          "flex items-center justify-between px-2.5 py-1.5 font-medium",
          tone === "add" && "text-emerald-400",
          tone === "remove" && "text-red-400",
        )}
      >
        <span className="flex items-center gap-2">
          <input
            type="checkbox"
            className="size-3.5 accent-primary"
            checked={allChecked}
            disabled={running}
            aria-label={t("sync.selectAll")}
            onChange={(e) =>
              onToggleAll(
                category,
                items.map((d) => d.pid),
                e.target.checked,
              )
            }
          />
          {title}
        </span>
        <span className="text-xs text-muted-foreground tabular-nums">
          {total}
          {tone !== "plain" && bytes > 0 ? ` · ${fmtSize(bytes)}` : null}
        </span>
      </div>
      {items.map((d) => (
        <div
          key={d.pid}
          className="flex items-center justify-between gap-2 border-t py-1 pr-2.5 pl-8 text-xs text-muted-foreground"
        >
          <span className="flex min-w-0 items-center gap-2">
            <input
              type="checkbox"
              className="size-3.5 shrink-0 accent-primary"
              checked={!unchecked.has(keyFor(d.pid))}
              disabled={running}
              aria-label={d.title}
              onChange={(e) => onToggle(keyFor(d.pid), e.target.checked)}
            />
            <span className="truncate text-foreground">{d.title}</span>
          </span>
          <span className="truncate">{d.artist}</span>
        </div>
      ))}
    </div>
  );
}
