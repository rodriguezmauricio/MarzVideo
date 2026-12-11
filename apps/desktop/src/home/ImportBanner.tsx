
import { Icon } from "../components/Icon";
import { useVideoImport, type ImportPhase, type ImportedVideo, type VideoImportApi } from "./videoImport";

const PHASE: Record<ImportPhase, string> = {
  checking: "Checking video",
  preparingVideo: "Preparing video",
  preparingAudio: "Preparing audio",
  saving: "Saving project",
};

export function ImportBanner({ api, onOpen }: { api: VideoImportApi; onOpen: (video: ImportedVideo) => void }) {
  const status = useVideoImport((s) => s.status);
  const { cancel, retry, closeBanner } = useVideoImport.getState();
  if (status.kind === "idle" || status.kind === "picking") return null;

  const running = status.kind === "running";
  const progress = running ? status.progress.percent : undefined;
  const percent = typeof progress === "number" && Number.isFinite(progress) ? Math.min(100, Math.max(0, Math.floor(progress))) : null;
  const lead = running
    ? status.cancelling ? "Cancelling import" : PHASE[status.progress.phase]
    : status.kind === "failed" ? "Could not import video." : "Import cancelled.";
  const detail = running ? status.cancelError : status.kind === "failed" ? status.error : undefined;

  return (
    <section className="h-banner h-import-banner" aria-label="Video import">
      <Icon name="down" size={16} turn={180} />
      <div className="h-import-content" role={status.kind === "failed" ? "alert" : "status"}>
        <div className="h-import-status">
          <b>{lead}</b>
          {status.file && <span className="faint" title={status.file.name}>{status.file.name}</span>}
        </div>
        {detail && <div className="h-import-detail">{detail}</div>}
      </div>
      {running ? (
        <>
          {percent !== null && <span className="faint" aria-hidden="true">{percent}%</span>}
          <button type="button" className="h-btn h-btn-line" onClick={() => void cancel(api)} disabled={status.cancelling || !status.cancelReady}>Cancel</button>
          {percent !== null && <div className="h-import-progress" role="progressbar" aria-label={PHASE[status.progress.phase]}
            aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}><i style={{ width: percent + "%" }} /></div>}
        </>
      ) : (
        <>
          <button type="button" className="h-btn h-btn-accent" onClick={() => void retry(api, onOpen)}>Retry</button>
          <button type="button" className="h-btn h-btn-line" onClick={closeBanner}>Close</button>
        </>
      )}
    </section>
  );
}
