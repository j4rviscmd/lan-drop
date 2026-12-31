import { useTransfers } from "@hooks/useTransfers";
import { fmtSize } from "@lib/format";
import { cn } from "@lib/utils";
import { Button } from "@ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@ui/card";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@ui/empty";
import { Progress } from "@ui/progress";
import { ArrowDownToLine, ArrowUpFromLine, Inbox } from "lucide-react";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";

export function TransfersCard() {
  const { transfers } = useTransfers();
  const { t } = useTranslation();
  const rootBytes = useMemo(() => {
    const sums = new Map<string, number>();
    for (const tr of transfers) {
      if (tr.path !== tr.root) sums.set(tr.root, (sums.get(tr.root) ?? 0) + tr.size);
    }
    return sums;
  }, [transfers]);

  return (
    // Why: at >=860px, Transfers and Selected split the left rail below Storage 1:1; the list scrolls internally.
    <Card className="min-[860px]:min-h-0 min-[860px]:flex-1">
      <CardHeader>
        <CardTitle className="text-[13px] tracking-[0.06em] text-muted-foreground uppercase">
          {t("transfers.title")}
        </CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col min-[860px]:min-h-0 min-[860px]:flex-1">
        {transfers.length === 0 ? (
          <Empty className="gap-2 rounded-none border-0 p-0">
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Inbox />
              </EmptyMedia>
              <EmptyTitle className="text-sm font-normal">{t("transfers.empty")}</EmptyTitle>
            </EmptyHeader>
          </Empty>
        ) : (
          <div className="flex flex-col gap-2.5 min-[860px]:flex-1 min-[860px]:overflow-y-auto">
            {transfers.map((tr) => {
              // Why: total=0 (size unknown yet) shows "…" until the first
              // progress event; the 100 clamp guards rounding (vanilla-JS parity).
              const pct = tr.total ? Math.min(100, Math.round((tr.received / tr.total) * 100)) : 0;
              const Icon = tr.direction === "in" ? ArrowDownToLine : ArrowUpFromLine;
              const done = tr.status === "done";
              const failed = tr.status === "failed";
              const cancelled = tr.status === "cancelled";
              const size = rootBytes.get(tr.path) ?? tr.size;
              // Why: retry restarts the whole root transfer (track/settle act on the root
              // path); child rows can inherit a stale retry closure from an earlier
              // standalone pull (rowOf spreads cur in src/lib/transfers.ts), so only
              // root rows offer Retry.
              const retry = tr.path === tr.root ? tr.retry : undefined;
              const cancel = tr.path === tr.root && tr.status === "active" ? tr.cancel : undefined;
              let label: string;
              if (done) label = fmtSize(size);
              else if (failed) label = t("transfers.failed");
              else if (cancelled) label = t("transfers.cancelled");
              else if (tr.total) label = `${pct}%`;
              else label = "…";
              return (
                <div key={tr.path} title={failed ? tr.error : undefined}>
                  <div className="flex items-center justify-between gap-2 text-[13px]">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <Icon
                        aria-hidden="true"
                        className="size-3.5 shrink-0 text-muted-foreground"
                      />
                      <span className="truncate" title={tr.file}>
                        {tr.file}
                      </span>
                    </span>
                    <span className="flex shrink-0 items-center gap-1.5">
                      <span
                        className={cn(
                          "text-xs text-muted-foreground tabular-nums",
                          failed && "text-destructive",
                        )}
                      >
                        {label}
                      </span>
                      {cancel ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          className="h-6 px-2 text-xs"
                          onClick={cancel}
                          aria-label={t("transfers.cancelFile", { file: tr.file })}
                        >
                          {t("transfers.cancel")}
                        </Button>
                      ) : null}
                      {(failed || cancelled) && retry ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          className="h-6 px-2 text-xs"
                          onClick={retry}
                          aria-label={t("transfers.retryFile", { file: tr.file })}
                        >
                          {t("transfers.retry")}
                        </Button>
                      ) : null}
                    </span>
                  </div>
                  <Progress
                    value={done ? 100 : pct}
                    className={cn(
                      "mt-1 h-1.5",
                      // Why: green "done" bar — parity with the vanilla #4aba8c.
                      done && "[&_[data-slot=progress-indicator]]:bg-emerald-600",
                      failed && "[&_[data-slot=progress-indicator]]:bg-destructive",
                      cancelled && "[&_[data-slot=progress-indicator]]:bg-muted-foreground",
                    )}
                    aria-label={t("transfers.fileProgress", { file: tr.file })}
                  />
                </div>
              );
            })}
          </div>
        )}
      </CardContent>
    </Card>
  );
}
