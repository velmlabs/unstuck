import type { SidecarErrorState } from '../bridge';

/** Says why the engine is not running. Other errors are shown where they happen. */
export function EngineError({ error }: { error: SidecarErrorState | null }) {
  if (error?.error !== 'engine_failed') return null;
  return (
    <div className="error-banner" role="alert">
      <strong>The browser engine isn&apos;t running.</strong> Unstuck keeps trying to start it. If this doesn&apos;t go away,
      reinstall Unstuck or check that your antivirus isn&apos;t blocking <span className="mono">unstuck-engine</span>.
      {error.detail ? <code className="error-detail">{error.detail}</code> : null}
    </div>
  );
}
