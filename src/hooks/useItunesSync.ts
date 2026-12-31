import { api } from "@lib/api";
import type {
  Diff,
  LastSync,
  LibrarySummary,
  RunSummary,
  SyncProgress,
  SyncSkip,
  SyncTarget,
} from "@lib/types";
import { useCallback, useEffect, useState } from "react";

export interface ItunesSync {
  library: LibrarySummary | null;
  target: SyncTarget;
  diff: Diff | null;
  error: string | null;
  actionError: string | null;
  loading: boolean;
  running: boolean;
  progress: SyncProgress | null;
  summary: RunSummary | null;
  lastSync: LastSync | null;
  restored: boolean;
  pickLibrary: () => Promise<void>;
  setTarget: (target: SyncTarget) => Promise<void>;
  reload: () => Promise<void>;
  runSync: (skip: SyncSkip) => Promise<void>;
  cancelSync: () => Promise<void>;
  restoreSync: () => Promise<void>;
}

export function useItunesSync(udid: string | null, paired: boolean): ItunesSync {
  const [library, setLibrary] = useState<LibrarySummary | null>(null);
  const [target, setTargetState] = useState<SyncTarget>({ songs: "All", videos: "All" });
  const [diff, setDiff] = useState<Diff | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<SyncProgress | null>(null);
  const [summary, setSummary] = useState<RunSummary | null>(null);
  const [lastSync, setLastSync] = useState<LastSync | null>(null);
  const [restored, setRestored] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [refreshKey, setRefreshKey] = useState(0);

  const reload = useCallback(async () => {
    setLoading(true);
    try {
      const s = await api.itunesLibrary();
      setLibrary(s.library);
      setTargetState(s.target);
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    const unlisten = api.onSyncProgress((p) => setProgress(p));
    return () => {
      void unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!paired || !udid || !library) {
      setDiff(null);
      setLastSync(null);
      return;
    }
    // A finished sync or undo bumps refreshKey; this effect re-reads the diff.
    void refreshKey;
    let alive = true;
    setLoading(true);
    void api
      .syncPreview(udid, target)
      .then((d) => {
        if (!alive) return;
        setDiff(d);
        setError(null);
      })
      .catch((e) => {
        if (!alive) return;
        setError(String(e));
        setDiff(null);
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    void api
      .syncLast(udid)
      .then((l) => {
        if (alive) setLastSync(l);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [paired, udid, library, target, refreshKey]);

  const pickLibrary = useCallback(async () => {
    const path = await api.pickXml();
    if (!path) return;
    setLoading(true);
    try {
      const summary = await api.setItunesLibrary(path);
      setLibrary(summary);
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  const setTarget = useCallback(async (t: SyncTarget) => {
    setTargetState(t);
    try {
      await api.setSyncTarget(t);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  const runSync = useCallback(
    async (skip: SyncSkip) => {
      if (!udid) return;
      setRunning(true);
      setProgress(null);
      setSummary(null);
      setRestored(false);
      setActionError(null);
      try {
        const r = await api.syncRun(udid, skip);
        setSummary(r);
      } catch (e) {
        setActionError(String(e));
      } finally {
        setRunning(false);
        setProgress(null);
        setRefreshKey((k) => k + 1);
      }
    },
    [udid],
  );

  const cancelSync = useCallback(async () => {
    try {
      await api.syncCancel();
    } catch (e) {
      setActionError(String(e));
    }
  }, []);

  const restoreSync = useCallback(async () => {
    if (!udid) return;
    setRunning(true);
    setProgress(null);
    setSummary(null);
    setRestored(false);
    setActionError(null);
    try {
      await api.syncRestore(udid);
      setRestored(true);
    } catch (e) {
      setActionError(String(e));
    } finally {
      setRunning(false);
      setRefreshKey((k) => k + 1);
    }
  }, [udid]);

  return {
    library,
    target,
    diff,
    error,
    actionError,
    loading,
    running,
    progress,
    summary,
    lastSync,
    restored,
    pickLibrary,
    setTarget,
    reload,
    runSync,
    cancelSync,
    restoreSync,
  };
}
