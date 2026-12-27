import type { CuDevice } from '../cu-devices';

/** Whoever changes what these say also changes `CONSENT_VERSION` in cu_settings.rs, so that everybody is asked again. */
const WHAT_IS_SENT: Record<CuDevice['kind'], string> = {
  here: 'Text and pictures of your screen, and copied text when a goal needs it, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default.',
  phone:
    "Text and pictures of the phone's screen, and sound it plays when the agent listens, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default. When a goal needs it, so are notifications of the apps you ticked, the names of quick settings, copied text and the words of voice messages.",
};

export function WhatIsSent({ kind }: { kind: CuDevice['kind'] }) {
  return <strong>{WHAT_IS_SENT[kind]}</strong>;
}

export function Agree({ disabled, onAgree }: { disabled: boolean; onAgree: () => void }) {
  return (
    <label className="row">
      <input type="checkbox" checked={false} disabled={disabled} onChange={onAgree} />I agree
    </label>
  );
}
