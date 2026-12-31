import { AppUpdateInitializer } from "@components/AppUpdateInitializer";
import { LanguageSwitch } from "@components/LanguageSwitch";
import { Shell } from "@components/Shell";
import { useServerInfo } from "@hooks/useServerInfo";
import { useToastPosition } from "@hooks/useToastPosition";
import { TransfersProvider } from "@hooks/useTransfers";
import { useTranslation } from "react-i18next";
import { ToastContainer } from "react-toastify";

export default function App() {
  const { info, refresh } = useServerInfo();
  const { t } = useTranslation();
  const [toastPosition, setToastPosition] = useToastPosition();

  return (
    <>
      {/* Why: PROD gate — dev builds have no released artifacts to compare
          against or install, so skip the startup update check entirely. */}
      {import.meta.env.PROD && <AppUpdateInitializer />}
      {info ? (
        <TransfersProvider loopbackPort={info.loopback_port}>
          {/* Why: refresh server_info so both the Storage card and USB Pull
              (which reuse info.upload_dir as destDir) follow the new folder. */}
          <Shell
            info={info}
            onUploadDirChanged={refresh}
            toastPosition={toastPosition}
            onToastPositionChange={setToastPosition}
          />
        </TransfersProvider>
      ) : (
        <main className="mx-auto max-w-[640px] p-5">
          <div className="flex items-center justify-between">
            <h1 className="m-0 text-[22px] font-semibold">
              lan<span className="text-primary">·</span>drop
            </h1>
            <LanguageSwitch />
          </div>
          <p className="mt-1 mb-0 text-[13px] text-muted-foreground">{t("app.startingServer")}</p>
        </main>
      )}
      {/* Why: theme="colored" and closeButton={false} preserve the previous sonner Toaster look
          (richColors with no close button) after the react-toastify migration. */}
      <ToastContainer position={toastPosition} theme="colored" closeButton={false} />
    </>
  );
}
