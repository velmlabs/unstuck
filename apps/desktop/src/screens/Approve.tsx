import type { ApproveDecision, PendingApproval } from '../bridge';

export interface ApproveProps {
  approval: PendingApproval;
  onDecision: (sessionId: string, decision: ApproveDecision) => Promise<void> | void;
}

export function Approve({ approval, onDecision }: ApproveProps) {
  return (
    <div className="card stack" role="dialog" aria-modal="true" aria-label="Approve agent connection" style={{ maxWidth: 420 }}>
      <h2 style={{ margin: 0, fontSize: 16 }}>Approve agent connection</h2>
      <p style={{ margin: 0 }}>
        Allow agent <strong>{approval.keyName}</strong> (key …{approval.keyHint.replace(/^…/, '')}) to use{' '}
        <strong>{approval.profileName}</strong>?
      </p>
      <div className="row">
        <button type="button" className="btn btn-primary" onClick={() => void onDecision(approval.sessionId, 'once')}>
          Allow once
        </button>
        <button type="button" className="btn" onClick={() => void onDecision(approval.sessionId, 'always')}>
          Always allow
        </button>
        <button type="button" className="btn btn-danger" onClick={() => void onDecision(approval.sessionId, 'deny')}>
          Deny
        </button>
      </div>
    </div>
  );
}
